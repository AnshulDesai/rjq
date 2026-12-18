//! glibc 2.34 `strptime`.

use super::civil::{CTm, is_leap, mon_yday};
use super::format::{MON_NAMES, WDAY_NAMES};
use super::locale::Locale;
use super::zone::{TimeZone, convert};

struct St {
    have_i: bool,
    have_wday: bool,
    have_yday: bool,
    have_mon: bool,
    have_mday: bool,
    have_uweek: bool,
    have_wweek: bool,
    is_pm: bool,
    want_century: bool,
    want_era: bool,
    want_xday: bool,
    week_no: i32,
    century: i32,
    decided: u8,
}

// glibc's ptime_locale_status: a C-locale strptime starts undecided, not raw.
const NOT: u8 = 0;
const LOC: u8 = 1;
const RAW: u8 = 2;

fn at(f: &[u8], i: usize) -> u8 {
    if i < f.len() { f[i] } else { 0 }
}

fn beats(e: usize, longest: Option<usize>) -> bool {
    match longest {
        None => true,
        Some(l) => e > l,
    }
}

fn is_space(c: u8) -> bool {
    c == b' ' || (9..=13).contains(&c)
}

struct P<'a> {
    s: &'a [u8],
    tz: &'a TimeZone,
    loc: &'a Locale,
}

impl<'a> P<'a> {
    fn at(&self, i: usize) -> u8 {
        if i < self.s.len() { self.s[i] } else { 0 }
    }

    fn skip_space(&self, mut rp: usize) -> usize {
        while is_space(self.at(rp)) {
            rp += 1;
        }
        rp
    }

    // get_number: skip space, read up to n digits while the value can still grow within `to`.
    fn number(&self, rp: &mut usize, from: i32, to: i32, n: i32) -> Option<i32> {
        *rp = self.skip_space(*rp);
        if !self.at(*rp).is_ascii_digit() {
            return None;
        }
        let mut val: i32 = 0;
        let mut left = n;
        loop {
            val = val * 10 + (self.at(*rp) - b'0') as i32;
            *rp += 1;
            left -= 1;
            if !(left > 0 && val * 10 <= to && self.at(*rp).is_ascii_digit()) {
                break;
            }
        }
        if val < from || val > to { None } else { Some(val) }
    }

    fn match_name(&self, rp: usize, name: &str) -> Option<usize> {
        let b = name.as_bytes();
        if rp + b.len() > self.s.len() {
            return None;
        }
        if self.s[rp..rp + b.len()].eq_ignore_ascii_case(b) { Some(rp + b.len()) } else { None }
    }

    // The longest full or three-letter name at `rp`, first index winning ties.
    fn longest_name(&self, rp: usize, names: &[&str]) -> Option<(usize, i32)> {
        let mut best: Option<(usize, i32)> = None;
        let mut i = 0;
        while i < names.len() {
            let full = self.match_name(rp, names[i]);
            let abbr = self.match_name(rp, &names[i][..3]);
            let mut k = 0;
            while k < 2 {
                let cand = if k == 0 { full } else { abbr };
                if let Some(e) = cand {
                    let better = match best {
                        None => true,
                        Some((b, _)) => e > b,
                    };
                    if better {
                        best = Some((e, i as i32));
                    }
                }
                k += 1;
            }
            i += 1;
        }
        best
    }

    // %a as glibc matches it, including the raw branch advancing `rp` on an abbreviation.
    fn weekday(&self, start: usize, s: &mut St) -> Option<(usize, i32)> {
        let mut rp = start;
        let mut longest: Option<usize> = None;
        let mut cnt_longest = -1;
        let mut decided_longest = s.decided;
        let mut cnt = 0;
        while cnt < 7 {
            let full = WDAY_NAMES[cnt as usize];
            let abbr = &full[..3];
            if s.decided != RAW {
                let names = [(&self.loc.day[cnt as usize], full), (&self.loc.abday[cnt as usize], abbr)];
                for (name, c_name) in names.iter() {
                    if let Some(e) = self.match_name(rp, name) {
                        if beats(e, longest) {
                            longest = Some(e);
                            cnt_longest = cnt;
                            if s.decided == NOT && name.as_str() != *c_name {
                                decided_longest = LOC;
                            }
                        }
                    }
                }
            }
            if s.decided != LOC {
                let mut hit: Option<usize> = None;
                if let Some(e) = self.match_name(rp, full) {
                    if beats(e, longest) {
                        hit = Some(e);
                    }
                }
                if hit.is_none() {
                    let trp = rp;
                    if let Some(e) = self.match_name(rp, abbr) {
                        rp = e;
                        if beats(trp, longest) {
                            hit = Some(trp);
                        }
                    }
                }
                if hit.is_some() {
                    longest = hit;
                    cnt_longest = cnt;
                    decided_longest = RAW;
                }
            }
            cnt += 1;
        }
        let e = longest?;
        s.decided = decided_longest;
        Some((e, cnt_longest))
    }

    // %b as glibc matches it: locale names (with alternative forms), then C names.
    fn month(&self, rp: usize, s: &mut St) -> Option<(usize, i32)> {
        let mut longest: Option<usize> = None;
        let mut cnt_longest = -1;
        let mut decided_longest = s.decided;
        let mut cnt = 0usize;
        while cnt < 12 {
            let full = MON_NAMES[cnt];
            let abbr = &full[..3];
            if s.decided != RAW {
                let l = self.loc;
                let names = [(&l.mon[cnt], full), (&l.abmon[cnt], abbr), (&l.altmon[cnt], full), (&l.abaltmon[cnt], abbr)];
                for (name, c_name) in names.iter() {
                    if let Some(e) = self.match_name(rp, name) {
                        if beats(e, longest) {
                            longest = Some(e);
                            cnt_longest = cnt as i32;
                            if s.decided == NOT && name.as_str() != *c_name {
                                decided_longest = LOC;
                            }
                        }
                    }
                }
            }
            if s.decided != LOC {
                let mut hit = None;
                for name in [full, abbr].iter() {
                    if let Some(e) = self.match_name(rp, name) {
                        if hit.is_none() && beats(e, longest) {
                            hit = Some(e);
                        }
                    }
                }
                if hit.is_some() {
                    longest = hit;
                    cnt_longest = cnt as i32;
                    decided_longest = RAW;
                }
            }
            cnt += 1;
        }
        let e = longest?;
        s.decided = decided_longest;
        Some((e, cnt_longest))
    }

    // %c, %x, %X, %r: try the locale's format, and fall back to the C one unless the locale was decided.
    fn composite(&self, rp: usize, loc_fmt: &str, c_fmt: &str, tm: &mut CTm, s: &mut St) -> Option<usize> {
        if s.decided != RAW {
            let got = if loc_fmt.is_empty() { None } else { self.run(rp, loc_fmt.as_bytes(), tm, s) };
            match got {
                Some(e) => {
                    if s.decided == NOT && loc_fmt != c_fmt {
                        s.decided = LOC;
                    }
                    return Some(e);
                }
                None => {
                    if s.decided == LOC {
                        return None;
                    }
                }
            }
            s.decided = RAW;
        }
        self.run(rp, c_fmt.as_bytes(), tm, s)
    }

    fn run(&self, start: usize, fmt: &[u8], tm: &mut CTm, s: &mut St) -> Option<usize> {
        let mut rp = start;
        let mut f = 0usize;
        while f < fmt.len() {
            if is_space(fmt[f]) {
                rp = self.skip_space(rp);
                f += 1;
                continue;
            }
            if fmt[f] != b'%' {
                if fmt[f] != self.at(rp) {
                    return None;
                }
                f += 1;
                rp += 1;
                continue;
            }
            f += 1;
            while matches!(at(fmt, f), b'-' | b'_' | b'0' | b'^' | b'#') {
                f += 1;
            }
            while at(fmt, f).is_ascii_digit() {
                f += 1;
            }
            let mut c = at(fmt, f);
            f += 1;
            let mut oy = false;
            if c == b'E' {
                c = at(fmt, f);
                f += 1;
                if !matches!(c, b'c' | b'C' | b'y' | b'Y' | b'x' | b'X') {
                    return None;
                }
                if (c == b'C' || c == b'y' || c == b'Y') && s.decided != RAW {
                    if c == b'y' {
                        tm.year = self.number(&mut rp, 0, 9999, 4)?;
                        s.want_era = true;
                        s.want_xday = true;
                        s.want_century = true;
                    }
                    if s.decided == LOC {
                        return None;
                    }
                    s.decided = RAW;
                }
            } else if c == b'O' {
                c = at(fmt, f);
                f += 1;
                if !matches!(c, b'b' | b'B' | b'h' | b'd' | b'e' | b'H' | b'I' | b'm' | b'M' | b'S' | b'U' | b'W' | b'V' | b'w' | b'y') {
                    return None;
                }
                if !matches!(c, b'b' | b'B' | b'h') {
                    // A second alternate-digit conversion finds no digits and fails, as in glibc.
                    if s.decided == LOC {
                        return None;
                    }
                    if s.decided == NOT {
                        s.decided = LOC;
                    }
                }
                oy = c == b'y';
            }
            match c {
                b'%' => {
                    if self.at(rp) != b'%' {
                        return None;
                    }
                    rp += 1;
                }
                b'a' | b'A' => {
                    let (e, i) = self.weekday(rp, s)?;
                    rp = e;
                    tm.wday = i;
                    s.have_wday = true;
                }
                b'b' | b'B' | b'h' => {
                    let (e, i) = self.month(rp, s)?;
                    rp = e;
                    tm.mon = i;
                    s.have_mon = true;
                    s.want_xday = true;
                }
                b'c' => {
                    rp = self.composite(rp, &self.loc.d_t_fmt, "%a %b %e %H:%M:%S %Y", tm, s)?;
                    s.want_xday = true;
                }
                b'C' => {
                    s.century = self.number(&mut rp, 0, 99, 2)?;
                    s.want_xday = true;
                }
                b'd' | b'e' => {
                    tm.mday = self.number(&mut rp, 1, 31, 2)?;
                    s.have_mday = true;
                    s.want_xday = true;
                }
                b'F' => {
                    rp = self.run(rp, b"%Y-%m-%d", tm, s)?;
                    s.want_xday = true;
                }
                b'x' => {
                    rp = self.composite(rp, &self.loc.d_fmt, "%m/%d/%y", tm, s)?;
                    s.want_xday = true;
                }
                b'D' => {
                    rp = self.run(rp, b"%m/%d/%y", tm, s)?;
                    s.want_xday = true;
                }
                b'k' | b'H' => {
                    tm.hour = self.number(&mut rp, 0, 23, 2)?;
                    s.have_i = false;
                }
                b'l' | b'I' => {
                    tm.hour = self.number(&mut rp, 1, 12, 2)? % 12;
                    s.have_i = true;
                }
                b'j' => {
                    tm.yday = self.number(&mut rp, 1, 366, 3)? - 1;
                    s.have_yday = true;
                }
                b'm' => {
                    tm.mon = self.number(&mut rp, 1, 12, 2)? - 1;
                    s.have_mon = true;
                    s.want_xday = true;
                }
                b'M' => tm.min = self.number(&mut rp, 0, 59, 2)?,
                b'n' | b't' => rp = self.skip_space(rp),
                b'p' => {
                    let mut done = false;
                    if s.decided != RAW {
                        if let Some(e) = self.match_name(rp, &self.loc.am) {
                            if self.loc.am != "AM" {
                                s.decided = LOC;
                            }
                            rp = e;
                            s.is_pm = false;
                            done = true;
                        } else if let Some(e) = self.match_name(rp, &self.loc.pm) {
                            if self.loc.pm != "PM" {
                                s.decided = LOC;
                            }
                            rp = e;
                            s.is_pm = true;
                            done = true;
                        } else {
                            s.decided = RAW;
                        }
                    }
                    if done {
                    } else if let Some(e) = self.match_name(rp, "AM") {
                        rp = e;
                        s.is_pm = false;
                    } else if let Some(e) = self.match_name(rp, "PM") {
                        rp = e;
                        s.is_pm = true;
                    } else {
                        return None;
                    }
                }
                b'r' => rp = self.composite(rp, &self.loc.t_fmt_ampm, "%I:%M:%S %p", tm, s)?,
                b'R' => rp = self.run(rp, b"%H:%M", tm, s)?,
                b's' => {
                    if !self.at(rp).is_ascii_digit() {
                        return None;
                    }
                    let mut secs: i64 = 0;
                    while self.at(rp).is_ascii_digit() {
                        secs = secs.wrapping_mul(10).wrapping_add((self.at(rp) - b'0') as i64);
                        rp += 1;
                    }
                    // jq#3771: read %s as UTC, since jq treats the result as UTC.
                    let g = convert(self.tz, secs, false)?;
                    *tm = g;
                }
                b'S' => tm.sec = self.number(&mut rp, 0, 61, 2)?,
                b'X' => rp = self.composite(rp, &self.loc.t_fmt, "%H:%M:%S", tm, s)?,
                b'T' => rp = self.run(rp, b"%H:%M:%S", tm, s)?,
                b'u' => {
                    tm.wday = self.number(&mut rp, 1, 7, 1)? % 7;
                    s.have_wday = true;
                }
                b'g' => {
                    self.number(&mut rp, 0, 99, 2)?;
                }
                b'G' => {
                    if !self.at(rp).is_ascii_digit() {
                        return None;
                    }
                    while self.at(rp).is_ascii_digit() {
                        rp += 1;
                    }
                }
                b'U' | b'W' => {
                    s.week_no = self.number(&mut rp, 0, 53, 2)?;
                    if c == b'U' {
                        s.have_uweek = true;
                    } else {
                        s.have_wweek = true;
                    }
                }
                b'V' => {
                    self.number(&mut rp, 0, 53, 2)?;
                }
                b'w' => {
                    tm.wday = self.number(&mut rp, 0, 6, 1)?;
                    s.have_wday = true;
                }
                b'y' => {
                    let v = self.number(&mut rp, 0, 99, 2)?;
                    tm.year = if v >= 69 { v } else { v + 100 };
                    if !oy {
                        s.want_century = true;
                    }
                    s.want_xday = true;
                }
                b'Y' => {
                    tm.year = self.number(&mut rp, 0, 9999, 4)? - 1900;
                    s.want_century = false;
                    s.want_xday = true;
                }
                b'Z' => {
                    rp = self.skip_space(rp);
                    while !is_space(self.at(rp)) && self.at(rp) != 0 {
                        rp += 1;
                    }
                }
                b'z' => {
                    rp = self.skip_space(rp);
                    if self.at(rp) == b'Z' {
                        rp += 1;
                        tm.gmtoff = 0;
                    } else {
                        if self.at(rp) != b'+' && self.at(rp) != b'-' {
                            return None;
                        }
                        let neg = self.at(rp) == b'-';
                        rp += 1;
                        let mut n = 0;
                        let mut val: i64 = 0;
                        while n < 4 && self.at(rp).is_ascii_digit() {
                            val = val * 10 + (self.at(rp) - b'0') as i64;
                            rp += 1;
                            n += 1;
                            if self.at(rp) == b':' && n == 2 && self.at(rp + 1).is_ascii_digit() {
                                rp += 1;
                            }
                        }
                        if n == 2 {
                            val *= 100;
                        } else if n != 4 || val % 100 >= 60 {
                            return None;
                        }
                        let off = (val / 100) * 3600 + (val % 100) * 60;
                        tm.gmtoff = if neg { -off } else { off };
                    }
                }
                _ => return None,
            }
        }
        Some(rp)
    }
}

fn day_of_the_week(tm: &mut CTm) {
    let corr_year = tm.year.wrapping_add(1900).wrapping_sub(if tm.mon < 2 { 1 } else { 0 });
    let q = corr_year / 4;
    let wday = 365i32
        .wrapping_mul(tm.year.wrapping_sub(70))
        .wrapping_sub(473)
        .wrapping_add(q - q / 25 + if q % 25 < 0 { 1 } else { 0 } + q / 25 / 4)
        .wrapping_add(mon_yday(false, tm.mon as i64) as i32)
        .wrapping_add(tm.mday)
        .wrapping_sub(1);
    tm.wday = (wday % 7 + 7) % 7;
}

fn day_of_the_year(tm: &mut CTm) {
    let d = mon_yday(is_leap(1900 + tm.year as i64), tm.mon as i64) as i32;
    tm.yday = d.wrapping_add(tm.mday).wrapping_sub(1);
}

fn mon_from_yday(tm: &mut CTm, s: &St) {
    let leap = is_leap(1900 + tm.year as i64);
    let mut t_mon: i64 = 0;
    while t_mon < 26 && mon_yday(leap, t_mon) <= tm.yday as i64 {
        t_mon += 1;
    }
    if !s.have_mon {
        tm.mon = (t_mon - 1) as i32;
    }
    if !s.have_mday {
        tm.mday = (tm.yday as i64 - mon_yday(leap, t_mon - 1) + 1) as i32;
    }
}

/// glibc's `strptime` on `tm`; the index where parsing stopped, or `None` on mismatch.
pub fn strptime(input: &[u8], fmt: &[u8], tm: &mut CTm, tz: &TimeZone, loc: &Locale) -> Option<usize> {
    let p = P { s: input, tz, loc };
    let mut s = St {
        have_i: false,
        have_wday: false,
        have_yday: false,
        have_mon: false,
        have_mday: false,
        have_uweek: false,
        have_wweek: false,
        is_pm: false,
        want_century: false,
        want_era: false,
        want_xday: false,
        week_no: 0,
        century: -1,
        decided: NOT,
    };
    let rp = p.run(0, fmt, tm, &mut s)?;
    if s.have_i && s.is_pm {
        tm.hour = tm.hour.wrapping_add(12);
    }
    if s.century != -1 {
        if s.want_century {
            tm.year = tm.year % 100 + (s.century - 19) * 100;
        } else {
            tm.year = (s.century - 19) * 100;
        }
    }
    if s.want_era && s.want_century && s.century == -1 && tm.year < 69 {
        tm.year = tm.year.wrapping_add(100);
    }
    if s.want_xday && !s.have_wday {
        if !(s.have_mon && s.have_mday) && s.have_yday {
            mon_from_yday(tm, &s);
            s.have_mon = true;
            s.have_mday = true;
        }
        if s.have_mon || (tm.mon as u32) <= 11 {
            day_of_the_week(tm);
        }
    }
    if s.want_xday && !s.have_yday && (s.have_mon || (tm.mon as u32) <= 11) {
        day_of_the_year(tm);
    }
    if (s.have_uweek || s.have_wweek) && s.have_wday {
        let save_wday = tm.wday;
        let save_mday = tm.mday;
        let save_mon = tm.mon;
        let w_offset = if s.have_uweek { 0 } else { 1 };
        tm.mday = 1;
        tm.mon = 0;
        day_of_the_week(tm);
        if s.have_mday {
            tm.mday = save_mday;
        }
        if s.have_mon {
            tm.mon = save_mon;
        }
        if !s.have_yday {
            tm.yday = (7 - (tm.wday - w_offset)) % 7 + (s.week_no - 1) * 7 + (save_wday - w_offset + 7) % 7;
        }
        if !s.have_mday || !s.have_mon {
            mon_from_yday(tm, &s);
        }
        tm.wday = save_wday;
    }
    Some(rp)
}
