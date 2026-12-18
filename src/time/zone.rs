//! Time zones as glibc 2.34 reads them: TZ strings, TZif files, leap seconds, and mktime.

use super::civil::{CTm, is_leap, mon_yday, offtime, ydhms};

const TZDEFAULT: &str = "/etc/localtime";
const TZDIR: &str = "/usr/share/zoneinfo";

#[derive(Clone, Debug)]
struct Rule {
    name: String,
    offset: i64,
    kind: u8,
    m: i64,
    n: i64,
    d: i64,
    secs: i64,
}

const J0: u8 = 0;
const J1: u8 = 1;
const MRULE: u8 = 2;

fn empty_rule() -> Rule {
    Rule { name: String::new(), offset: 0, kind: J0, m: 0, n: 0, d: 0, secs: 0 }
}

#[derive(Clone, Debug)]
struct Posix {
    rules: Vec<Rule>,
}

#[derive(Clone, Debug)]
struct TType {
    offset: i64,
    isdst: bool,
    idx: usize,
    isstd: bool,
    isgmt: bool,
}

#[derive(Clone, Debug)]
struct TzFile {
    trans: Vec<i64>,
    idxs: Vec<usize>,
    types: Vec<TType>,
    names: Vec<u8>,
    leaps: Vec<(i64, i64)>,
    spec: Option<Posix>,
}

/// A loaded time zone: the TZif data in use, or else the POSIX rules.
#[derive(Clone, Debug)]
pub struct TimeZone {
    file: Option<TzFile>,
    rules: Posix,
}

struct Cursor<'a> {
    s: &'a [u8],
    p: usize,
}

impl<'a> Cursor<'a> {
    fn at(&self, k: usize) -> u8 {
        if self.p + k < self.s.len() { self.s[self.p + k] } else { 0 }
    }
}

fn is_space(c: u8) -> bool {
    c == b' ' || (9..=13).contains(&c)
}

// sscanf's %hu: optional space and sign, then digits, wrapped to 16 bits.
fn scan_hu(s: &[u8], start: usize) -> Option<(i64, usize)> {
    let mut p = start;
    while p < s.len() && is_space(s[p]) {
        p += 1;
    }
    let mut neg = false;
    if p < s.len() && (s[p] == b'+' || s[p] == b'-') {
        neg = s[p] == b'-';
        p += 1;
    }
    let d0 = p;
    let mut v: u64 = 0;
    while p < s.len() && s[p].is_ascii_digit() {
        v = v.wrapping_mul(10).wrapping_add((s[p] - b'0') as u64);
        p += 1;
    }
    if p == d0 {
        return None;
    }
    let mut w = (v & 0xffff) as i64;
    if neg {
        w = (65536 - w) & 0xffff;
    }
    Some((w, p))
}

// sscanf "%hu%n:%hu%n:%hu%n": returns the fields read and the end of the last one.
fn scan_hms(s: &[u8], start: usize, out: &mut [i64; 3]) -> (usize, usize) {
    let mut p = start;
    let mut consumed = start;
    let mut count = 0;
    while count < 3 {
        if count > 0 {
            if p < s.len() && s[p] == b':' {
                p += 1;
            } else {
                break;
            }
        }
        match scan_hu(s, p) {
            Some((v, e)) => {
                out[count] = v;
                p = e;
                consumed = e;
                count += 1;
            }
            None => break,
        }
    }
    (count, consumed)
}

fn parse_tzname(c: &mut Cursor, rules: &mut [Rule], which: usize) -> bool {
    let mut p = c.p;
    while p < c.s.len() && c.s[p].is_ascii_alphabetic() {
        p += 1;
    }
    let mut name_start = c.p;
    let mut len = p - c.p;
    if len < 3 {
        if c.at(0) != b'<' {
            return false;
        }
        name_start = c.p + 1;
        p = name_start;
        while p < c.s.len() && (c.s[p].is_ascii_alphanumeric() || c.s[p] == b'+' || c.s[p] == b'-') {
            p += 1;
        }
        len = p - name_start;
        if p >= c.s.len() || c.s[p] != b'>' || len < 3 {
            return false;
        }
        p += 1;
    }
    rules[which].name = String::from_utf8_lossy(&c.s[name_start..name_start + len]).to_string();
    c.p = p;
    true
}

fn parse_offset(c: &mut Cursor, rules: &mut [Rule], which: usize) -> bool {
    let ch = c.at(0);
    if which == 0 && (ch == 0 || (ch != b'+' && ch != b'-' && !ch.is_ascii_digit())) {
        return false;
    }
    let mut sign: i64 = -1;
    if ch == b'+' || ch == b'-' {
        if ch == b'-' {
            sign = 1;
        }
        c.p += 1;
    }
    let mut f = [0i64; 3];
    let (n, consumed) = scan_hms(c.s, c.p, &mut f);
    if n > 0 {
        let off = f[2].min(59) + f[1].min(59) * 60 + f[0].min(24) * 3600;
        rules[which].offset = sign * off;
        c.p = consumed;
    } else if which == 0 {
        rules[0].offset = 0;
        return false;
    } else {
        rules[1].offset = rules[0].offset + 3600;
    }
    true
}

fn parse_rule(c: &mut Cursor, r: &mut Rule, which: usize) -> bool {
    if c.at(0) == b',' {
        c.p += 1;
    }
    let ch = c.at(0);
    if ch == b'J' || ch.is_ascii_digit() {
        r.kind = if ch == b'J' { J1 } else { J0 };
        if r.kind == J1 {
            c.p += 1;
            if !c.at(0).is_ascii_digit() {
                return false;
            }
        }
        let mut v: u64 = 0;
        while c.at(0).is_ascii_digit() {
            v = v.saturating_mul(10).saturating_add((c.at(0) - b'0') as u64);
            c.p += 1;
        }
        if v > 365 || (r.kind == J1 && v == 0) {
            return false;
        }
        r.d = v as i64;
    } else if ch == b'M' {
        r.kind = MRULE;
        let mut vals = [0i64; 3];
        let mut p = c.p + 1;
        let mut k = 0;
        while k < 3 {
            if k > 0 {
                if p < c.s.len() && c.s[p] == b'.' {
                    p += 1;
                } else {
                    return false;
                }
            }
            match scan_hu(c.s, p) {
                Some((v, e)) => {
                    vals[k] = v;
                    p = e;
                }
                None => return false,
            }
            k += 1;
        }
        r.m = vals[0];
        r.n = vals[1];
        r.d = vals[2];
        if r.m < 1 || r.m > 12 || r.n < 1 || r.n > 5 || r.d > 6 {
            return false;
        }
        c.p = p;
    } else if ch == 0 {
        r.kind = MRULE;
        if which == 0 {
            r.m = 3;
            r.n = 2;
        } else {
            r.m = 11;
            r.n = 1;
        }
        r.d = 0;
    } else {
        return false;
    }
    let ch = c.at(0);
    if ch != 0 && ch != b'/' && ch != b',' {
        return false;
    }
    if ch == b'/' {
        c.p += 1;
        if c.at(0) == 0 {
            return false;
        }
        let negative = c.at(0) == b'-';
        if negative {
            c.p += 1;
        }
        let mut f = [2i64, 0, 0];
        let (_, consumed) = scan_hms(c.s, c.p, &mut f);
        c.p = consumed;
        let secs = f[0] * 3600 + f[1] * 60 + f[2];
        r.secs = if negative { -secs } else { secs };
    } else {
        r.secs = 7200;
    }
    true
}

// __tzset_parse_tz; also returns whether glibc would try the posixrules file.
fn parse_posix(s: &[u8]) -> (Posix, bool) {
    let mut rules = vec![empty_rule(), empty_rule()];
    let mut want_default = false;
    let mut c = Cursor { s, p: 0 };
    let ok0 = parse_tzname(&mut c, &mut rules, 0);
    if ok0 && parse_offset(&mut c, &mut rules, 0) {
        if c.at(0) != 0 {
            if parse_tzname(&mut c, &mut rules, 1) {
                parse_offset(&mut c, &mut rules, 1);
                if c.at(0) == 0 || (c.at(0) == b',' && c.at(1) == 0) {
                    want_default = true;
                }
            }
            let mut r0 = rules[0].clone();
            let ok = parse_rule(&mut c, &mut r0, 0);
            rules[0] = r0;
            if ok {
                let mut r1 = rules[1].clone();
                parse_rule(&mut c, &mut r1, 1);
                rules[1] = r1;
            }
        } else {
            rules[1].name = rules[0].name.clone();
            rules[1].offset = rules[0].offset;
        }
    }
    (Posix { rules }, want_default)
}

fn utc_rules() -> Posix {
    let mut r = empty_rule();
    r.name = "UTC".to_string();
    Posix { rules: vec![r.clone(), r] }
}

fn be(b: &[u8], p: usize, w: usize) -> Option<i64> {
    if p + w > b.len() {
        return None;
    }
    let mut v: u64 = 0;
    let mut i = 0;
    while i < w {
        v = (v << 8) | b[p + i] as u64;
        i += 1;
    }
    if w == 4 { Some(v as u32 as i32 as i64) } else { Some(v as i64) }
}

fn parse_tzif(b: &[u8]) -> Option<TzFile> {
    if b.len() < 44 || &b[0..4] != b"TZif" {
        return None;
    }
    let mut base = 0usize;
    let mut width = 4usize;
    if b[4] >= b'2' {
        let c = counts(b, 0)?;
        base = 44 + c[3] * 5 + c[4] * 6 + c[5] + c[2] * 8 + c[1] + c[0];
        if base + 44 > b.len() || &b[base..base + 4] != b"TZif" {
            return None;
        }
        width = 8;
    }
    let c = counts(b, base)?;
    let (n_isgmt, n_isstd, n_leaps, n_trans, n_types, n_chars) = (c[0], c[1], c[2], c[3], c[4], c[5]);
    if n_types == 0 || n_isstd > n_types || n_isgmt > n_types {
        return None;
    }
    let mut p = base + 44;
    let mut trans = Vec::new();
    for _ in 0..n_trans {
        trans.push(be(b, p, width)?);
        p += width;
    }
    let mut idxs = Vec::new();
    for _ in 0..n_trans {
        let t = *b.get(p)? as usize;
        if t >= n_types {
            return None;
        }
        idxs.push(t);
        p += 1;
    }
    let mut types = Vec::new();
    for _ in 0..n_types {
        let offset = be(b, p, 4)?;
        let isdst = *b.get(p + 4)?;
        let idx = *b.get(p + 5)? as usize;
        if isdst > 1 || idx > n_chars {
            return None;
        }
        types.push(TType { offset, isdst: isdst == 1, idx, isstd: false, isgmt: false });
        p += 6;
    }
    let mut names = b.get(p..p + n_chars)?.to_vec();
    names.push(0);
    p += n_chars;
    let mut leaps = Vec::new();
    for _ in 0..n_leaps {
        let t = be(b, p, width)?;
        let corr = be(b, p + width, 4)?;
        leaps.push((t, corr));
        p += width + 4;
    }
    for i in 0..n_isstd {
        types[i].isstd = *b.get(p)? != 0;
        p += 1;
    }
    for i in 0..n_isgmt {
        types[i].isgmt = *b.get(p)? != 0;
        p += 1;
    }
    let mut spec = None;
    if width == 8 && p + 1 < b.len() && b[p] == b'\n' {
        let body = &b[p + 1..b.len() - 1];
        let mut end = 0;
        while end < body.len() && body[end] != 0 {
            end += 1;
        }
        if end > 0 {
            spec = Some(parse_posix(&body[..end]).0);
        }
    }
    Some(TzFile { trans, idxs, types, names, leaps, spec })
}

fn counts(b: &[u8], base: usize) -> Option<[usize; 6]> {
    let mut c = [0usize; 6];
    let mut i = 0;
    while i < 6 {
        let v = be(b, base + 20 + i * 4, 4)?;
        if v < 0 || v > 1_000_000 {
            return None;
        }
        c[i] = v as usize;
        i += 1;
    }
    Some(c)
}

fn read_tzif(path: &str) -> Option<TzFile> {
    match std::fs::read(path) {
        Ok(b) => parse_tzif(&b),
        Err(_) => None,
    }
}

fn tzdir() -> String {
    match std::env::var("TZDIR") {
        Ok(d) if !d.is_empty() => d,
        _ => TZDIR.to_string(),
    }
}

fn zone_path(file: &str) -> String {
    if file.starts_with('/') { file.to_string() } else { format!("{}/{}", tzdir(), file) }
}

// __tzfile_default: the posixrules history, moved to the user's offsets and names.
fn tzfile_default(std: &Rule, dst: &Rule) -> Option<TzFile> {
    let mut f = read_tzif(&zone_path("posixrules"))?;
    if f.types.len() < 2 {
        return None;
    }
    let (mut rule_std, mut rule_dst) = (0i64, 0i64);
    let (mut std_set, mut dst_set) = (false, false);
    let mut i = f.trans.len();
    while i > 0 && !(std_set && dst_set) {
        i -= 1;
        let t = &f.types[f.idxs[i]];
        if !std_set && !t.isdst {
            std_set = true;
            rule_std = t.offset;
        } else if !dst_set && t.isdst {
            dst_set = true;
            rule_dst = t.offset;
        }
    }
    if f.trans.is_empty() {
        rule_std = f.types[0].offset;
        rule_dst = rule_std;
    } else if !dst_set {
        rule_dst = rule_std;
    }
    let mut isdst = false;
    let mut k = 0;
    while k < f.trans.len() {
        let tt = f.types[f.idxs[k]].clone();
        f.idxs[k] = if tt.isdst { 1 } else { 0 };
        if tt.isstd {
            if !tt.isgmt {
                f.trans[k] += std.offset - rule_std;
            }
        } else if isdst {
            f.trans[k] += dst.offset - rule_dst;
        } else {
            f.trans[k] += std.offset - rule_std;
        }
        isdst = tt.isdst;
        k += 1;
    }
    let mut names = std.name.as_bytes().to_vec();
    names.push(0);
    let dst_idx = names.len();
    names.extend_from_slice(dst.name.as_bytes());
    names.push(0);
    f.names = names;
    f.types = vec![
        TType { offset: std.offset, isdst: false, idx: 0, isstd: false, isgmt: false },
        TType { offset: dst.offset, isdst: true, idx: dst_idx, isstd: false, isgmt: false },
    ];
    Some(f)
}

impl TimeZone {
    /// The zone named by the TZ environment variable, read as glibc's `tzset` does.
    pub fn from_env() -> TimeZone {
        match std::env::var_os("TZ") {
            None => TimeZone::from_spec(None),
            Some(v) => TimeZone::from_spec(Some(&v.to_string_lossy())),
        }
    }

    /// The zone for a TZ value; `None` means TZ is unset.
    pub fn from_spec(tz: Option<&str>) -> TimeZone {
        let spec: String = match tz {
            None => TZDEFAULT.to_string(),
            Some("") => "Universal".to_string(),
            Some(s) => s.strip_prefix(':').unwrap_or(s).to_string(),
        };
        if !spec.is_empty() {
            if let Some(f) = read_tzif(&zone_path(&spec)) {
                return TimeZone { file: Some(f), rules: utc_rules() };
            }
        }
        if spec.is_empty() || spec == TZDEFAULT {
            return TimeZone { file: None, rules: utc_rules() };
        }
        let (rules, want_default) = parse_posix(spec.as_bytes());
        if want_default {
            if let Some(f) = tzfile_default(&rules.rules[0], &rules.rules[1]) {
                return TimeZone { file: Some(f), rules };
            }
        }
        TimeZone { file: None, rules }
    }

    /// The `tzname[isdst]` that tzset leaves, which strftime's %Z falls back on.
    pub fn tzname(&self, isdst: i32) -> String {
        let f = match &self.file {
            None => return self.rules.rules[if isdst > 0 { 1 } else { 0 }].name.clone(),
            Some(f) => f,
        };
        let mut names: [Option<String>; 2] = [None, None];
        let mut i = f.trans.len();
        while i > 0 {
            i -= 1;
            let ty = &f.types[f.idxs[i]];
            let d = if ty.isdst { 1 } else { 0 };
            if names[d].is_none() {
                names[d] = Some(type_name(f, ty));
                if names[1 - d].is_some() {
                    break;
                }
            }
        }
        let std = match &names[0] {
            Some(n) => n.clone(),
            None => type_name(f, &f.types[0]),
        };
        if isdst > 0 {
            if let Some(n) = &names[1] {
                return n.clone();
            }
        }
        std
    }
}

fn compute_change(r: &Rule, year: i32) -> i64 {
    let mut t: i64 = 0;
    if year > 1970 {
        let days = (year - 1970)
            .wrapping_mul(365)
            .wrapping_add((year - 1) / 4 - 1970 / 4)
            .wrapping_sub((year - 1) / 100 - 1970 / 100)
            .wrapping_add((year - 1) / 400 - 1970 / 400);
        t = days as i64 * 86400;
    }
    let leap = is_leap(year as i64);
    if r.kind == J1 {
        t += (r.d - 1) * 86400;
        if r.d >= 60 && leap {
            t += 86400;
        }
    } else if r.kind == J0 {
        t += r.d * 86400;
    } else {
        t += mon_yday(leap, r.m - 1) * 86400;
        let m1 = (r.m + 9) % 12 + 1;
        let yy0 = if r.m <= 2 { year as i64 - 1 } else { year as i64 };
        let yy1 = yy0 / 100;
        let yy2 = yy0 % 100;
        let mut dow = ((26 * m1 - 2) / 10 + 1 + yy2 + yy2 / 4 + yy1 / 4 - 2 * yy1) % 7;
        if dow < 0 {
            dow += 7;
        }
        let mut d = r.d - dow;
        if d < 0 {
            d += 7;
        }
        let mdays = mon_yday(leap, r.m) - mon_yday(leap, r.m - 1);
        let mut i = 1;
        while i < r.n {
            if d + 7 >= mdays {
                break;
            }
            d += 7;
            i += 1;
        }
        t += d * 86400;
    }
    t - r.offset + r.secs
}

// __tz_compute: (gmtoff, isdst, zone) under POSIX rules for a UTC year.
fn posix_local(p: &Posix, t: i64, utc_year: i32) -> (i64, i32, String) {
    let c0 = compute_change(&p.rules[0], utc_year + 1900);
    let c1 = compute_change(&p.rules[1], utc_year + 1900);
    let isdst = if c0 > c1 { t < c1 || t >= c0 } else { t >= c0 && t < c1 };
    let r = &p.rules[if isdst { 1 } else { 0 }];
    (r.offset, if isdst { 1 } else { 0 }, r.name.clone())
}

fn type_name(f: &TzFile, ty: &TType) -> String {
    let mut e = ty.idx;
    while e < f.names.len() && f.names[e] != 0 {
        e += 1;
    }
    String::from_utf8_lossy(&f.names[ty.idx.min(e)..e]).to_string()
}

// __tzfile_compute's local part.
fn file_local(f: &TzFile, t: i64) -> (i64, i32, String) {
    let n = f.trans.len();
    let ty: &TType;
    if n == 0 || t < f.trans[0] {
        let mut i = 0;
        while i < f.types.len() && f.types[i].isdst {
            i += 1;
        }
        if i == f.types.len() {
            i = 0;
        }
        ty = &f.types[i];
    } else if t >= f.trans[n - 1] && f.spec.is_some() {
        if let Some(p) = &f.spec {
            if let Some(u) = offtime(t, 0) {
                return posix_local(p, t, u.year);
            }
        }
        ty = &f.types[f.idxs[n - 1]];
    } else {
        let (mut lo, mut hi) = (0usize, n);
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if t < f.trans[mid] { hi = mid } else { lo = mid }
        }
        ty = &f.types[f.idxs[lo]];
    }
    (ty.offset, if ty.isdst { 1 } else { 0 }, type_name(f, ty))
}

// The leap-second correction in force at `t`, and how many leap seconds `t` lands on.
fn leap_at(f: &TzFile, t: i64) -> (i64, i32) {
    let mut i = f.leaps.len();
    loop {
        if i == 0 {
            return (0, 0);
        }
        i -= 1;
        if t >= f.leaps[i].0 {
            break;
        }
    }
    let corr = f.leaps[i].1;
    let mut hit = 0;
    let prev = if i == 0 { 0 } else { f.leaps[i - 1].1 };
    if t == f.leaps[i].0 && corr > prev {
        hit = 1;
        while i > 0 && f.leaps[i].0 == f.leaps[i - 1].0 + 1 && f.leaps[i].1 == f.leaps[i - 1].1 + 1 {
            hit += 1;
            i -= 1;
        }
    }
    (corr, hit)
}

/// glibc's `gmtime_r` (`local` false) or `localtime_r` (`local` true) in zone `tz`.
pub fn convert(tz: &TimeZone, t: i64, local: bool) -> Option<CTm> {
    let (mut off, mut isdst, mut zone) = (0i64, 0i32, "GMT".to_string());
    let (mut corr, mut hit) = (0i64, 0i32);
    match &tz.file {
        Some(f) => {
            if local {
                let r = file_local(f, t);
                off = r.0;
                isdst = r.1;
                zone = r.2;
            }
            let l = leap_at(f, t);
            corr = l.0;
            hit = l.1;
        }
        None => {
            let u = offtime(t, 0)?;
            if local {
                let r = posix_local(&tz.rules, t, u.year);
                off = r.0;
                isdst = r.1;
                zone = r.2;
            }
        }
    }
    let mut tm = offtime(t, off.wrapping_sub(corr))?;
    tm.sec += hit;
    tm.isdst = isdst;
    tm.gmtoff = off;
    tm.zone = Some(zone);
    Some(tm)
}

// ranged_convert: on overflow, the convertible time nearest `t` on the way to 0.
fn ranged_convert(tz: &TimeZone, t: &mut i64, local: bool) -> Option<CTm> {
    if let Some(tm) = convert(tz, *t, local) {
        return Some(tm);
    }
    let (mut ok, mut bad) = (0i64, *t);
    let mut oktm: Option<CTm> = None;
    loop {
        let mid = (ok >> 1) + (bad >> 1) + ((ok | bad) & 1);
        if mid == ok || mid == bad {
            break;
        }
        match convert(tz, mid, local) {
            Some(tm) => {
                ok = mid;
                oktm = Some(tm);
            }
            None => bad = mid,
        }
    }
    if oktm.is_some() {
        *t = ok;
    }
    oktm
}

fn isdst_differ(a: i32, b: i32) -> bool {
    ((a == 0) != (b == 0)) && a >= 0 && b >= 0
}

fn tm_diff(year: i64, yday: i64, hour: i64, min: i64, sec: i64, tm: &CTm) -> i64 {
    ydhms(year, yday, hour, min, sec)
        - ydhms(tm.year as i64, tm.yday as i64, tm.hour as i64, tm.min as i64, tm.sec as i64)
}

/// glibc's `__mktime_internal`: `timegm` (`local` false) or `mktime`, as (time, normalized tm).
pub fn mktime_internal(tz: &TimeZone, req: &CTm, local: bool) -> Option<(i64, CTm)> {
    let mut remaining_probes = 6;
    let sec_requested = req.sec as i64;
    let isdst = req.isdst;
    let mut dst2 = false;
    let mon_rem = req.mon % 12;
    let neg_rem: i32 = if mon_rem < 0 { 1 } else { 0 };
    let mon_years = (req.mon / 12 - neg_rem) as i64;
    let year = req.year as i64 + mon_years;
    let yday = mon_yday(is_leap(year + 1900), (mon_rem + 12 * neg_rem) as i64) - 1 + req.mday as i64;
    let (hour, min) = (req.hour as i64, req.min as i64);
    let sec = sec_requested.clamp(0, 59);
    let t0 = ydhms(year, yday, hour, min, sec);
    let (mut t, mut t1, mut t2) = (t0, t0, t0);
    let mut tm;
    let mut found = false;
    loop {
        tm = ranged_convert(tz, &mut t, local)?;
        let dt = tm_diff(year, yday, hour, min, sec, &tm);
        if dt == 0 {
            break;
        }
        let osc = tm.isdst < 0
            || if isdst < 0 { !dst2 || tm.isdst != 0 } else { (isdst != 0) != (tm.isdst != 0) };
        if t == t1 && t != t2 && osc {
            found = true;
            break;
        }
        remaining_probes -= 1;
        if remaining_probes == 0 {
            return None;
        }
        t1 = t2;
        t2 = t;
        t += dt;
        dst2 = tm.isdst != 0;
    }
    if !found && isdst_differ(isdst, tm.isdst) {
        let stride: i64 = 601200;
        let delta_bound: i64 = 536454000 / 2 + stride;
        let mut delta = stride;
        let mut matched = false;
        'probe: while delta < delta_bound {
            let mut direction: i64 = -1;
            while direction <= 1 {
                let mut ot = t + delta * direction;
                let otm = ranged_convert(tz, &mut ot, local)?;
                if !isdst_differ(isdst, otm.isdst) {
                    let gt = ot + tm_diff(year, yday, hour, min, sec, &otm);
                    if let Some(g) = convert(tz, gt, local) {
                        tm = g;
                        t = gt;
                        matched = true;
                        break 'probe;
                    }
                }
                direction += 2;
            }
            delta += stride;
        }
        if !matched {
            return None;
        }
    }
    if sec_requested != tm.sec as i64 {
        let mut adj: i64 = if sec == 0 && tm.sec == 60 { 1 } else { 0 };
        adj = adj - sec + sec_requested;
        t += adj;
        tm = convert(tz, t, local)?;
    }
    Some((t, tm))
}
