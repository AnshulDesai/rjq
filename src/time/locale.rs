//! LC_TIME names and formats, read from glibc's locale data as `setlocale(LC_ALL, "")` would.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// The LC_TIME items strftime and strptime use.
pub struct Locale {
    pub abday: Vec<String>,
    pub day: Vec<String>,
    pub abmon: Vec<String>,
    pub mon: Vec<String>,
    pub altmon: Vec<String>,
    pub abaltmon: Vec<String>,
    pub am: String,
    pub pm: String,
    pub d_t_fmt: String,
    pub d_fmt: String,
    pub t_fmt: String,
    pub t_fmt_ampm: String,
}

fn strings(v: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for s in v.iter() {
        out.push(s.to_string());
    }
    out
}

/// The C (POSIX) locale.
pub fn c_locale() -> Locale {
    let abmon = strings(&["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]);
    let mon = strings(&[
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
        "December",
    ]);
    Locale {
        abday: strings(&["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]),
        day: strings(&["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]),
        altmon: mon.clone(),
        abaltmon: abmon.clone(),
        abmon,
        mon,
        am: "AM".to_string(),
        pm: "PM".to_string(),
        d_t_fmt: "%a %b %e %H:%M:%S %Y".to_string(),
        d_fmt: "%m/%d/%y".to_string(),
        t_fmt: "%H:%M:%S".to_string(),
        t_fmt_ampm: "%I:%M:%S %p".to_string(),
    }
}

const LOCALE_DIR: &str = "/usr/lib/locale";
const ARCHIVE_MAGIC: u32 = 0xde02_0109;
// LIMAGIC(LC_TIME) in glibc's localeinfo.h.
const LC_TIME_MAGIC: u32 = 0x2003_1115 ^ 2;
const LC_TIME: usize = 2;
const NCATEGORIES: usize = 13;
// _NL_ITEM_INDEX of ABDAY_1, DAY_1, ABMON_1, MON_1, AM_STR, PM_STR, D_T_FMT, D_FMT, T_FMT, T_FMT_AMPM,
// ALTMON_1 and _NL_ABALTMON_1.
const ITEMS: [usize; 12] = [0, 7, 14, 26, 38, 39, 40, 41, 42, 43, 111, 135];

/// The locale LC_TIME resolves to from LC_ALL, LC_TIME and LANG, or C if it can't be loaded.
pub fn from_env() -> Locale {
    let mut name = String::new();
    for var in ["LC_ALL", "LC_TIME", "LANG"] {
        if let Ok(v) = std::env::var(var) {
            if !v.is_empty() {
                name = v;
                break;
            }
        }
    }
    if name.is_empty() || name == "C" || name == "POSIX" || name.contains('/') {
        return c_locale();
    }
    let norm = normalize(&name);
    for n in [name.as_str(), norm.as_str()] {
        if let Some(blob) = from_archive(n) {
            if let Some(l) = parse_lc_time(&blob) {
                return l;
            }
        }
        if let Ok(blob) = std::fs::read(format!("{}/{}/LC_TIME", LOCALE_DIR, n)) {
            if let Some(l) = parse_lc_time(&blob) {
                return l;
            }
        }
    }
    c_locale()
}

// glibc's _nl_normalize_codeset: "aa_DJ.UTF-8@x" becomes "aa_DJ.utf8@x".
fn normalize(name: &str) -> String {
    let (base, rest) = match name.find('.') {
        Some(i) => (&name[..i], &name[i + 1..]),
        None => return name.to_string(),
    };
    let (codeset, modifier) = match rest.find('@') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let mut cs = String::new();
    let mut digits_only = true;
    for c in codeset.chars() {
        if c.is_ascii_alphanumeric() {
            cs.push(c.to_ascii_lowercase());
            if !c.is_ascii_digit() {
                digits_only = false;
            }
        }
    }
    if digits_only {
        cs = format!("iso{}", cs);
    }
    format!("{}.{}{}", base, cs, modifier)
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    if i + 4 > b.len() {
        return None;
    }
    Some(u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]))
}

fn read_at(f: &mut File, off: u64, len: usize) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

// Looks `name` up in locale-archive by scanning its name table, and returns the LC_TIME blob.
fn from_archive(name: &str) -> Option<Vec<u8>> {
    let mut f = File::open(format!("{}/locale-archive", LOCALE_DIR)).ok()?;
    let head = read_at(&mut f, 0, 56)?;
    if u32_at(&head, 0)? != ARCHIVE_MAGIC {
        return None;
    }
    let nh_off = u32_at(&head, 8)? as u64;
    let nh_size = u32_at(&head, 16)? as usize;
    let table = read_at(&mut f, nh_off, nh_size.checked_mul(12)?)?;
    let want = name.as_bytes();
    let mut i = 0;
    while i < nh_size {
        let name_off = u32_at(&table, i * 12 + 4)? as u64;
        let rec_off = u32_at(&table, i * 12 + 8)? as u64;
        i += 1;
        if name_off == 0 {
            continue;
        }
        let got = match read_at(&mut f, name_off, want.len() + 1) {
            Some(g) => g,
            None => continue,
        };
        if &got[..want.len()] != want || got[want.len()] != 0 {
            continue;
        }
        let rec = read_at(&mut f, rec_off, 4 + NCATEGORIES * 8)?;
        let off = u32_at(&rec, 4 + LC_TIME * 8)? as u64;
        let len = u32_at(&rec, 8 + LC_TIME * 8)? as usize;
        return read_at(&mut f, off, len);
    }
    None
}

fn item(blob: &[u8], idx: usize) -> Option<String> {
    let n = u32_at(blob, 4)? as usize;
    if idx >= n {
        return None;
    }
    let start = u32_at(blob, 8 + idx * 4)? as usize;
    if start >= blob.len() {
        return None;
    }
    let mut end = start;
    while end < blob.len() && blob[end] != 0 {
        end += 1;
    }
    Some(String::from_utf8_lossy(&blob[start..end]).into_owned())
}

fn items(blob: &[u8], first: usize, count: usize) -> Option<Vec<String>> {
    let mut v = Vec::new();
    let mut k = 0;
    while k < count {
        v.push(item(blob, first + k)?);
        k += 1;
    }
    Some(v)
}

fn parse_lc_time(blob: &[u8]) -> Option<Locale> {
    if u32_at(blob, 0)? != LC_TIME_MAGIC {
        return None;
    }
    Some(Locale {
        abday: items(blob, ITEMS[0], 7)?,
        day: items(blob, ITEMS[1], 7)?,
        abmon: items(blob, ITEMS[2], 12)?,
        mon: items(blob, ITEMS[3], 12)?,
        altmon: items(blob, ITEMS[10], 12)?,
        abaltmon: items(blob, ITEMS[11], 12)?,
        am: item(blob, ITEMS[4])?,
        pm: item(blob, ITEMS[5])?,
        d_t_fmt: item(blob, ITEMS[6])?,
        d_fmt: item(blob, ITEMS[7])?,
        t_fmt: item(blob, ITEMS[8])?,
        t_fmt_ampm: item(blob, ITEMS[9])?,
    })
}
