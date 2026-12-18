//! jq's date builtins with glibc 2.34 semantics.

mod civil;
mod format;
mod locale;
mod parse;
mod zone;

#[cfg(test)]
mod tests;

use civil::CTm;
pub use locale::{c_locale, from_env as locale_from_env, Locale};
pub use zone::TimeZone;
use zone::{convert, mktime_internal};

/// A broken-down time as jq shows it: full year, month 0-11, seconds keeping any fraction.
#[derive(Clone, Debug, PartialEq)]
pub struct Tm {
    pub year: i64,
    pub mon: i64,
    pub mday: i64,
    pub hour: i64,
    pub min: i64,
    pub sec: f64,
    pub wday: i64,
    pub yday: i64,
    pub gmtoff: i64,
    pub zone: String,
}

/// The error jq raises when a timestamp has no broken-down time.
pub const CONVERT_ERROR: &str = "error converting number of seconds since epoch to datetime";

impl Tm {
    /// The eight numbers jq puts in a broken-down time array.
    pub fn to_numbers(&self) -> [f64; 8] {
        [
            self.year as f64,
            self.mon as f64,
            self.mday as f64,
            self.hour as f64,
            self.min as f64,
            self.sec,
            self.wday as f64,
            self.yday as f64,
        ]
    }

    /// The broken-down time for up to eight jq array numbers, missing ones as jq fills them; `None` on nan or infinity.
    pub fn from_numbers(nums: &[f64]) -> Option<Tm> {
        let mut f = [1900f64, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let mut i = 0;
        while i < nums.len() && i < 8 {
            if !nums[i].is_finite() {
                return None;
            }
            f[i] = nums[i];
            i += 1;
        }
        Some(Tm {
            year: f[0] as i64,
            mon: f[1] as i64,
            mday: f[2] as i64,
            hour: f[3] as i64,
            min: f[4] as i64,
            sec: f[5],
            wday: f[6] as i64,
            yday: f[7] as i64,
            gmtoff: 0,
            zone: String::new(),
        })
    }
}

fn from_ctm(c: &CTm, fsecs: f64) -> Tm {
    Tm {
        year: c.year as i64 + 1900,
        mon: c.mon as i64,
        mday: c.mday as i64,
        hour: c.hour as i64,
        min: c.min as i64,
        sec: c.sec as f64 + (fsecs - fsecs.floor()),
        wday: c.wday as i64,
        yday: c.yday as i64,
        gmtoff: c.gmtoff,
        zone: match &c.zone {
            Some(z) => z.clone(),
            None => String::new(),
        },
    }
}

// jq#3645: floor the seconds and reject what does not fit in a time_t.
fn seconds_to_time_t(s: f64) -> Option<i64> {
    let w = s.floor();
    let limit = 9223372036854775808.0;
    if !w.is_finite() || w < -limit || w >= limit { None } else { Some(w as i64) }
}

// Only fields an int cannot hold are carried, so a leap second's 60 survives for glibc.
fn carry(f: &mut [f64; 8], field: usize, next: usize, unit: f64, per_next: f64) {
    if f[field] >= i32::MIN as f64 && f[field] <= i32::MAX as f64 {
        return;
    }
    let c = (f[field] / unit).trunc();
    f[field] -= c * unit;
    f[next] += c * per_next;
}

// jv2tm: truncate, carry whole units upward (jq#3731), then normalize with timegm or mktime.
fn jv2tm(tz: &TimeZone, tm: &Tm, local: bool) -> Option<CTm> {
    let mut f = tm.to_numbers();
    let mut i = 0;
    while i < 8 {
        if !f[i].is_finite() {
            return None;
        }
        f[i] = f[i].trunc();
        i += 1;
    }
    f[0] -= 1900.0;
    carry(&mut f, 5, 4, 60.0, 1.0);
    carry(&mut f, 4, 3, 60.0, 1.0);
    carry(&mut f, 3, 2, 24.0, 1.0);
    carry(&mut f, 2, 0, 146097.0, 400.0);
    carry(&mut f, 1, 0, 12.0, 1.0);
    let mut v = [0i32; 8];
    i = 0;
    while i < 8 {
        if i <= 5 && (f[i] < i32::MIN as f64 || f[i] > i32::MAX as f64) {
            return None;
        }
        v[i] = f[i].clamp(i32::MIN as f64, i32::MAX as f64) as i32;
        i += 1;
    }
    let mut c = CTm::zero();
    c.year = v[0];
    c.mon = v[1];
    c.mday = v[2];
    c.hour = v[3];
    c.min = v[4];
    c.sec = v[5];
    c.wday = v[6];
    c.yday = v[7];
    if local {
        c.isdst = -1;
    }
    match mktime_internal(tz, &c, local) {
        Some((_, n)) => c = n,
        None => {
            if c.isdst >= 0 {
                c.zone = Some(tz.tzname(c.isdst));
            }
        }
    }
    Some(c)
}

fn epoch_of(tz: &TimeZone, c: &CTm, local: bool) -> i64 {
    match mktime_internal(tz, c, local) {
        Some((t, _)) => t,
        None => -1,
    }
}

fn c_str(s: &str) -> &[u8] {
    let b = s.as_bytes();
    let mut n = 0;
    while n < b.len() && b[n] != 0 {
        n += 1;
    }
    &b[..n]
}

fn run_format(tz: &TimeZone, tm: &Tm, fmt: &str, local: bool, loc: &Locale) -> Result<String, String> {
    let name = if local { "strflocaltime/1" } else { "strftime/1" };
    let c = match jv2tm(tz, tm, local) {
        Some(c) => c,
        None => return Err(format!("{} requires parsed datetime inputs", name)),
    };
    // jq#3771: %s of a UTC time is its timegm value, not a local-time mktime.
    let s_value = epoch_of(tz, &c, local);
    let f = c_str(fmt);
    let fail = format!("{}: unknown system failure", name);
    match format::format(f, &c, s_value, false, f.len() + 100, loc) {
        Some(out) => {
            if out.is_empty() && !f.is_empty() {
                return Err(fail);
            }
            Ok(String::from_utf8_lossy(&out).to_string())
        }
        None => Err(fail),
    }
}

/// jq's `gmtime` in zone `tz`, which only contributes leap seconds.
pub fn gmtime_tz(tz: &TimeZone, t: f64) -> Result<Tm, String> {
    let secs = match seconds_to_time_t(t) {
        Some(s) => s,
        None => return Err(CONVERT_ERROR.to_string()),
    };
    match convert(tz, secs, false) {
        Some(c) => Ok(from_ctm(&c, t)),
        None => Err(CONVERT_ERROR.to_string()),
    }
}

/// jq's `localtime` in zone `tz`.
pub fn localtime_tz(tz: &TimeZone, t: f64) -> Result<Tm, String> {
    let secs = match seconds_to_time_t(t) {
        Some(s) => s,
        None => return Err(CONVERT_ERROR.to_string()),
    };
    match convert(tz, secs, true) {
        Some(c) => Ok(from_ctm(&c, t)),
        None => Err(CONVERT_ERROR.to_string()),
    }
}

/// jq's `mktime`: the broken-down time read as UTC (jq#2865 keeps this, unlike C's mktime).
pub fn mktime_tz(tz: &TimeZone, tm: &Tm) -> Result<f64, String> {
    let c = match jv2tm(tz, tm, false) {
        Some(c) => c,
        None => return Err("mktime requires parsed datetime inputs".to_string()),
    };
    match mktime_internal(tz, &c, false) {
        Some((t, _)) => Ok(t as f64),
        None => Err("invalid gmtime representation".to_string()),
    }
}

/// jq's `strftime` with glibc conversions in the C locale.
pub fn strftime_tz(tz: &TimeZone, tm: &Tm, fmt: &str) -> Result<String, String> {
    run_format(tz, tm, fmt, false, &c_locale())
}

/// jq's `strflocaltime` in the C locale: the fields are read as local time in `tz` first.
pub fn strflocaltime_tz(tz: &TimeZone, tm: &Tm, fmt: &str) -> Result<String, String> {
    run_format(tz, tm, fmt, true, &c_locale())
}

fn set_tm_wday(c: &mut CTm) {
    let full = 1900 + c.year as i64;
    let mut century = full / 100;
    let mut year = full % 100;
    if c.mon < 2 {
        year -= 1;
        if year < 0 {
            year += 100;
            century -= 1;
        }
    }
    let mut mon = c.mon as i64 - 1;
    if mon < 1 {
        mon += 12;
    }
    let shift = (2.6 * mon as f64 - 0.2).floor() as i64;
    let q = (year as f64 / 4.0).floor() as i64 + (century as f64 / 4.0).floor() as i64;
    let mut wday = (c.mday as i64 + shift + year + q - 2 * century) % 7;
    if wday < 0 {
        wday += 7;
    }
    c.wday = wday as i32;
}

fn set_tm_yday(c: &mut CTm) {
    let d = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let year = 1900 + c.year as i64;
    let leap_day = if c.mon > 1 && civil::is_leap(year) { 1 } else { 0 };
    let mut mon = c.mon.unsigned_abs() as usize;
    if mon > 11 {
        mon %= 12;
    }
    c.yday = d[mon] + leap_day + c.mday - 1;
}

/// jq's `strptime`, plus any unparsed tail that starts with white space, which jq appends to the array.
pub fn strptime_full_tz(tz: &TimeZone, text: &str, fmt: &str) -> Result<(Tm, String), String> {
    strptime_full_loc(tz, text, fmt, &c_locale())
}

fn strptime_full_loc(tz: &TimeZone, text: &str, fmt: &str, loc: &Locale) -> Result<(Tm, String), String> {
    let input = c_str(text);
    let f = c_str(fmt);
    let mut c = CTm::zero();
    c.wday = 8;
    c.yday = 367;
    let end = parse::strptime(input, f, &mut c, tz, loc);
    let bad = match end {
        None => true,
        Some(e) => e < input.len() && !(input[e] == b' ' || (9..=13).contains(&input[e])),
    };
    if bad {
        let shown = String::from_utf8_lossy(input);
        let fs = String::from_utf8_lossy(f);
        return Err(format!("date \"{}\" does not match format \"{}\"", shown, fs));
    }
    let end = end.unwrap_or(input.len());
    if c.wday == 8 && c.mday != 0 && c.mon >= 0 && c.mon <= 11 {
        set_tm_wday(&mut c);
    }
    if c.yday == 367 && c.mday != 0 && c.mon >= 0 && c.mon <= 11 {
        set_tm_yday(&mut c);
    }
    // jq#2195: apply a %z offset to a parsed date so the result is UTC, as mktime and todate assume.
    if c.gmtoff != 0 && c.mday != 0 {
        let mut u = c.clone();
        u.isdst = 0;
        if let Some((t, _)) = mktime_internal(tz, &u, false) {
            if let Some(g) = convert(tz, t.wrapping_sub(c.gmtoff), false) {
                c = g;
            }
        }
    }
    let rest = String::from_utf8_lossy(&input[end..]).to_string();
    Ok((from_ctm(&c, 0.0), rest))
}

/// jq's `strptime` in zone `tz`, dropping any unparsed tail.
pub fn strptime_tz(tz: &TimeZone, text: &str, fmt: &str) -> Result<Tm, String> {
    match strptime_full_tz(tz, text, fmt) {
        Ok((tm, _)) => Ok(tm),
        Err(e) => Err(e),
    }
}

/// jq's `gmtime` under the zone in TZ.
pub fn gmtime(t: f64) -> Result<Tm, String> {
    gmtime_tz(&TimeZone::from_env(), t)
}

/// jq's `localtime` under the zone in TZ.
pub fn localtime(t: f64) -> Result<Tm, String> {
    localtime_tz(&TimeZone::from_env(), t)
}

/// jq's `mktime` under the zone in TZ.
pub fn mktime(tm: &Tm) -> Result<f64, String> {
    mktime_tz(&TimeZone::from_env(), tm)
}

/// jq's `strftime` under the zone in TZ and the locale `loc`.
pub fn strftime(tm: &Tm, fmt: &str, loc: &Locale) -> Result<String, String> {
    run_format(&TimeZone::from_env(), tm, fmt, false, loc)
}

/// jq's `strflocaltime` under the zone in TZ and the locale `loc`.
pub fn strflocaltime(tm: &Tm, fmt: &str, loc: &Locale) -> Result<String, String> {
    run_format(&TimeZone::from_env(), tm, fmt, true, loc)
}

/// jq's `strptime` under the zone in TZ and the locale `loc`.
pub fn strptime(text: &str, fmt: &str, loc: &Locale) -> Result<Tm, String> {
    strptime_full_loc(&TimeZone::from_env(), text, fmt, loc).map(|(tm, _)| tm)
}

/// Seconds since the epoch, to the microsecond like gettimeofday.
pub fn now() -> f64 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as f64 + d.subsec_micros() as f64 / 1000000.0,
        Err(e) => -e.duration().as_secs_f64(),
    }
}
