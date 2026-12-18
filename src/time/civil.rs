//! Calendar arithmetic and the C `struct tm` the time builtins work on.

pub const SECS_PER_DAY: i64 = 86400;

/// Days before each month, as glibc's `__mon_yday`, with the leap row after the common row.
pub const MON_YDAY: [i64; 26] = [
    0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334, 365, 0, 31, 60, 91, 121, 152, 182, 213,
    244, 274, 305, 335, 366,
];

/// A broken-down time with C `int` fields, as glibc fills it.
#[derive(Clone, Debug, PartialEq)]
pub struct CTm {
    pub sec: i32,
    pub min: i32,
    pub hour: i32,
    pub mday: i32,
    pub mon: i32,
    pub year: i32,
    pub wday: i32,
    pub yday: i32,
    pub isdst: i32,
    pub gmtoff: i64,
    pub zone: Option<String>,
}

impl CTm {
    /// A zeroed broken-down time, as after `memset`.
    pub fn zero() -> CTm {
        CTm {
            sec: 0,
            min: 0,
            hour: 0,
            mday: 0,
            mon: 0,
            year: 0,
            wday: 0,
            yday: 0,
            isdst: 0,
            gmtoff: 0,
            zone: None,
        }
    }
}

/// Whether `y` is a Gregorian leap year.
pub fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

/// Days before month `idx` of row `leap` in `MON_YDAY`, reading on into the next row like C does.
pub fn mon_yday(leap: bool, idx: i64) -> i64 {
    let base: i64 = if leap { 13 } else { 0 };
    let i = base + idx;
    if i < 0 || i >= 26 {
        return 0;
    }
    MON_YDAY[i as usize]
}

fn leaps_thru_end_of(y: i64) -> i64 {
    y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400)
}

/// Days from 1970-01-01 to January 1st of full year `y`.
pub fn days_before_year(y: i64) -> i64 {
    365 * (y - 1970) + leaps_thru_end_of(y - 1) - leaps_thru_end_of(1969)
}

/// Seconds since the epoch of the given fields read as UTC; `tm_year` counts from 1900.
pub fn ydhms(tm_year: i64, yday: i64, hour: i64, min: i64, sec: i64) -> i64 {
    ((days_before_year(tm_year + 1900) + yday) * 24 + hour) * 3600 + min * 60 + sec
}

/// glibc's `__offtime`: break down `t + offset`, or `None` if the year overflows an `int`.
pub fn offtime(t: i64, offset: i64) -> Option<CTm> {
    let mut days = t / SECS_PER_DAY;
    let mut rem = t % SECS_PER_DAY + offset;
    days += rem.div_euclid(SECS_PER_DAY);
    rem = rem.rem_euclid(SECS_PER_DAY);
    let mut tm = CTm::zero();
    tm.hour = (rem / 3600) as i32;
    tm.min = (rem % 3600 / 60) as i32;
    tm.sec = (rem % 60) as i32;
    tm.wday = (4 + days).rem_euclid(7) as i32;
    let mut y: i64 = 1970;
    while days < 0 || days >= if is_leap(y) { 366 } else { 365 } {
        let yg = y + days / 365 - if days % 365 < 0 { 1 } else { 0 };
        days -= (yg - y) * 365 + leaps_thru_end_of(yg - 1) - leaps_thru_end_of(y - 1);
        y = yg;
    }
    let tm_year = y - 1900;
    if tm_year < i32::MIN as i64 || tm_year > i32::MAX as i64 {
        return None;
    }
    tm.year = tm_year as i32;
    tm.yday = days as i32;
    let leap = is_leap(y);
    let mut m: i64 = 11;
    while days < mon_yday(leap, m) {
        m -= 1;
    }
    tm.mon = m as i32;
    tm.mday = (days - mon_yday(leap, m) + 1) as i32;
    Some(tm)
}
