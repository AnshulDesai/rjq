use super::*;

fn utc() -> TimeZone {
    TimeZone::from_spec(Some("UTC"))
}

fn tm(v: &[f64]) -> Tm {
    Tm::from_numbers(v).unwrap()
}

#[test]
fn gmtime_basic() {
    let g = gmtime_tz(&utc(), 1425599621.25).unwrap();
    assert_eq!(g.to_numbers(), [2015.0, 2.0, 5.0, 23.0, 53.0, 41.25, 4.0, 63.0]);
    let h = gmtime_tz(&utc(), -0.5).unwrap();
    assert_eq!(h.to_numbers(), [1969.0, 11.0, 31.0, 23.0, 59.0, 59.5, 3.0, 364.0]);
    assert_eq!(gmtime_tz(&utc(), 1e20).unwrap_err(), CONVERT_ERROR);
    assert_eq!(gmtime_tz(&utc(), f64::NAN).unwrap_err(), CONVERT_ERROR);
}

#[test]
fn mktime_carries_and_errors() {
    let z = utc();
    assert_eq!(mktime_tz(&z, &tm(&[1969.0, 11.0, 31.0, 23.0, 59.0, 59.0])).unwrap(), -1.0);
    assert_eq!(mktime_tz(&z, &tm(&[2015.0, 0.0, 1.0, 0.0, 0.0, 3e9])).unwrap(), 4420070400.0);
    assert!(mktime_tz(&z, &tm(&[1e10, 0.0, 1.0])).is_err());
    assert_eq!(mktime_tz(&z, &tm(&[-5877985.0, 0.0, 2147625901.0])).unwrap(), 1420070400.0);
}

#[test]
fn strftime_flags() {
    let z = utc();
    let t = tm(&[2015.0, 2.0, 5.0, 23.0, 51.0, 47.0, 4.0, 63.0]);
    let s = strftime_tz(&z, &t, "%-5d|%_5d|%05d|%010a|%^a|%#Z|%^q|%5%|%E%|%6z|%-6z|%10D|%c|%G-%V|%s").unwrap();
    assert_eq!(s, "    5|    5|00005|0000000Thu|THU|gmt|%^Q|    %|%|     +000000|     +     0|  03/05/15|Thu Mar  5 23:51:47 2015|2015-10|1425599507");
    assert_eq!(strftime_tz(&z, &t, "%9999Y").unwrap_err(), "strftime/1: unknown system failure");
}

#[test]
fn strptime_cases() {
    let z = utc();
    let (a, rest) = strptime_full_tz(&z, "2015-03-05 ", "%Y-%m-%d").unwrap();
    assert_eq!(a.to_numbers(), [2015.0, 2.0, 5.0, 0.0, 0.0, 0.0, 4.0, 63.0]);
    assert_eq!(rest, " ");
    let b = strptime_tz(&z, "10:20", "%H:%M").unwrap();
    assert_eq!(b.to_numbers(), [1900.0, 0.0, 0.0, 10.0, 20.0, 0.0, 8.0, 367.0]);
    let c = strptime_tz(&z, "2015-03-05T23:51:47+0530", "%FT%T%z").unwrap();
    assert_eq!(c.to_numbers(), [2015.0, 2.0, 5.0, 18.0, 21.0, 47.0, 4.0, 63.0]);
    assert!(strptime_tz(&z, "2015x", "%Y").is_err());
}

#[test]
fn posix_zone_rules() {
    let z = TimeZone::from_spec(Some("EST5EDT,M3.2.0,M11.1.0"));
    let summer = localtime_tz(&z, 1435000000.0).unwrap();
    assert_eq!((summer.hour, summer.gmtoff, summer.zone.as_str()), (15, -14400, "EDT"));
    let winter = localtime_tz(&z, 1420070400.0).unwrap();
    assert_eq!((winter.hour, winter.gmtoff, winter.zone.as_str()), (19, -18000, "EST"));
    let s = strflocaltime_tz(&z, &summer, "%H:%M %Z %z %s").unwrap();
    assert_eq!(s, "15:06 EDT -0400 1435000000");
}

#[test]
fn huge_width_does_not_allocate() {
    let z = utc();
    let t = tm(&[2015.0, 2.0, 5.0]);
    assert!(strftime_tz(&z, &t, "%2147483647d").is_err());
    assert!(strftime_tz(&z, &t, "%99999999999999999999c").is_err());
}

#[test]
fn spring_forward_gap_prefers_dst() {
    let z = TimeZone::from_spec(Some("EST5EDT,M3.2.0,M11.1.0"));
    let s = strflocaltime_tz(&z, &tm(&[2007.0, 2.0, 11.0, 2.0, 30.0]), "%H:%M %Z %s").unwrap();
    assert_eq!(s, "03:30 EDT 1173598200");
}

#[test]
fn leap_second_survives_with_right_zone() {
    if std::fs::metadata("/usr/share/zoneinfo/right/UTC").is_err() {
        return;
    }
    let z = TimeZone::from_spec(Some("right/UTC"));
    let g = gmtime_tz(&z, 1483228826.0).unwrap();
    assert_eq!((g.min, g.sec), (59, 60.0));
    assert_eq!(strftime_tz(&z, &g, "%T").unwrap(), "23:59:60");
    assert_eq!(mktime_tz(&z, &g).unwrap(), 1483228826.0);
}

#[test]
fn strptime_glibc_quirks() {
    let z = utc();
    let a = strptime_tz(&z, "2015 10 4", "%Ey").unwrap();
    assert_eq!(a.year, 2010);
    assert!(strptime_tz(&z, "05 06", "%Od %Om").is_err());
    let b = strptime_tz(&z, "2015 366", "%Y %j").unwrap();
    assert_eq!((b.mon, b.mday), (24, 31));
    let c = strptime_tz(&z, "1425599507", "%s").unwrap();
    assert_eq!(mktime_tz(&z, &c).unwrap(), 1425599507.0);
}

#[test]
fn posix_rules_before_1970_use_1970_dates() {
    let z = TimeZone::from_spec(Some("AEST-10AEDT,M10.1.0,M4.1.0/3"));
    let t = localtime_tz(&z, -1e9).unwrap();
    assert_eq!(t.zone, "AEDT");
}
