use super::tables;

/// Oniguruma ctype numbers for the POSIX classes, which index POSIX_DATA.
pub const CT_NEWLINE: usize = 0;
pub const CT_ALPHA: usize = 1;
pub const CT_DIGIT: usize = 4;
pub const CT_SPACE: usize = 9;
pub const CT_XDIGIT: usize = 11;
pub const CT_WORD: usize = 12;

/// A sorted list of inclusive code point ranges.
pub type Ranges = Vec<(u32, u32)>;

fn digit(c: u8) -> u32 {
    match c {
        b'A'..=b'Z' => (c - b'A') as u32,
        b'a'..=b'z' => (c - b'a') as u32 + 26,
        b'0'..=b'9' => (c - b'0') as u32 + 52,
        b'+' => 62,
        _ => 63,
    }
}

/// Decodes one PROP_DATA entry.
pub fn decode(data: &str) -> Ranges {
    let bytes = data.as_bytes();
    let mut out = Vec::new();
    let mut nums = [0u32; 2];
    let mut k = 0;
    let mut prev = 0u32;
    let mut acc = 0u32;
    let mut shift = 0;
    let mut i = 0;
    while i < bytes.len() {
        let d = digit(bytes[i]);
        acc |= (d & 31) << shift;
        shift += 5;
        if d >= 32 {
            nums[k] = acc;
            k += 1;
            acc = 0;
            shift = 0;
            if k == 2 {
                let s = prev + nums[0];
                let e = s + nums[1];
                out.push((s, e));
                prev = e + 1;
                k = 0;
            }
        }
        i += 1;
    }
    out
}

/// Ranges of a POSIX ctype.
pub fn posix(ctype: usize) -> Ranges {
    decode(tables::PROP_DATA[tables::POSIX_DATA[ctype] as usize])
}

/// Looks up a \p{...} name; returns the ctype (POSIX index or PROP_DATA index + 15).
pub fn property(name: &str) -> Option<usize> {
    let mut key = String::new();
    for c in name.chars() {
        if c as u32 >= 0x80 {
            return None;
        }
        if c != ' ' && c != '-' && c != '_' {
            key.push(c.to_ascii_lowercase());
        }
    }
    if key.len() >= 61 {
        return None;
    }
    let names = &tables::PROP_NAMES;
    let mut lo = 0;
    let mut hi = names.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        let n = names[mid];
        if n == key.as_str() {
            let data = tables::PROP_INDEX[mid] as usize;
            let mut p = 0;
            while p < tables::POSIX_DATA.len() {
                if tables::POSIX_DATA[p] as usize == data && posix_name_matches(p, &key) {
                    return Some(p);
                }
                p += 1;
            }
            return Some(data + 15);
        }
        if n < key.as_str() {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    None
}

// POSIX ctypes are only chosen for their own names; aliases sharing data stay plain properties.
fn posix_name_matches(p: usize, key: &str) -> bool {
    let names = [
        "newline", "alpha", "blank", "cntrl", "digit", "graph", "lower", "print", "posixpunct",
        "space", "upper", "xdigit", "word", "alnum", "ascii",
    ];
    names[p] == key
}

/// Ranges of a ctype returned by `property`.
pub fn ctype_ranges(ctype: usize) -> Ranges {
    if ctype < 15 {
        posix(ctype)
    } else {
        decode(tables::PROP_DATA[ctype - 15])
    }
}

/// Binary search in sorted, non-overlapping ranges.
pub fn in_ranges(r: &[(u32, u32)], c: u32) -> bool {
    let mut lo = 0;
    let mut hi = r.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        if c < r[mid].0 {
            hi = mid;
        } else if c > r[mid].1 {
            lo = mid + 1;
        } else {
            return true;
        }
    }
    false
}

fn find_u32(keys: &[u32], c: u32) -> Option<usize> {
    let mut lo = 0;
    let mut hi = keys.len();
    while lo < hi {
        let mid = (lo + hi) / 2;
        if keys[mid] == c {
            return Some(mid);
        }
        if keys[mid] < c {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    None
}

/// Full case fold of `c` if it differs from `c` (Oniguruma's unfold_key).
pub fn fold_of(c: u32) -> Option<Vec<u32>> {
    if let Some(i) = find_u32(&tables::FOLD1_FROM, c) {
        return Some(vec![tables::FOLD1_TO[i]]);
    }
    if let Some(i) = find_u32(&tables::FOLDM_FROM, c) {
        let mut v = Vec::new();
        let mut k = 0;
        while k < 3 {
            let x = tables::FOLDM_TO[i * 3 + k];
            if x != 0 {
                v.push(x);
            }
            k += 1;
        }
        return Some(v);
    }
    None
}

/// Simple fold: the single-code fold of `c`, or `c`.
pub fn fold1(c: u32) -> u32 {
    match find_u32(&tables::FOLD1_FROM, c) {
        Some(i) => tables::FOLD1_TO[i],
        None => c,
    }
}

fn unfold_tables(n: usize) -> (&'static [u32], &'static [u32], &'static [u32]) {
    match n {
        1 => (&tables::UNFOLD1_KEYS, &tables::UNFOLD1_STARTS, &tables::UNFOLD1_CODES),
        2 => (&tables::UNFOLD2_KEYS, &tables::UNFOLD2_STARTS, &tables::UNFOLD2_CODES),
        _ => (&tables::UNFOLD3_KEYS, &tables::UNFOLD3_STARTS, &tables::UNFOLD3_CODES),
    }
}

/// Codes whose full fold is exactly `key`, in CaseFolding.txt order.
pub fn unfolds(key: &[u32]) -> Vec<u32> {
    let n = key.len();
    let (keys, starts, codes) = unfold_tables(n);
    let count = starts.len() - 1;
    let mut i = 0;
    while i < count {
        let mut same = true;
        let mut k = 0;
        while k < n {
            if keys[i * n + k] != key[k] {
                same = false;
                break;
            }
            k += 1;
        }
        if same {
            let mut v = Vec::new();
            let mut j = starts[i] as usize;
            while j < starts[i + 1] as usize {
                v.push(codes[j]);
                j += 1;
            }
            return v;
        }
        i += 1;
    }
    Vec::new()
}

/// Number of fold groups of length `n`.
pub fn unfold_count(n: usize) -> usize {
    unfold_tables(n).1.len() - 1
}

/// Fold group `i` of length `n`: its key and the codes folding to it.
pub fn unfold_group(n: usize, i: usize) -> (Vec<u32>, Vec<u32>) {
    let (keys, starts, codes) = unfold_tables(n);
    let mut key = Vec::new();
    let mut k = 0;
    while k < n {
        key.push(keys[i * n + k]);
        k += 1;
    }
    let mut v = Vec::new();
    let mut j = starts[i] as usize;
    while j < starts[i + 1] as usize {
        v.push(codes[j]);
        j += 1;
    }
    (key, v)
}

/// One alternative from Oniguruma's get_case_fold_codes_by_str.
#[derive(Clone, Debug)]
pub struct FoldItem {
    pub chars: usize,
    pub codes: Vec<u32>,
}

fn variants(c: u32) -> Vec<u32> {
    let mut v = vec![c];
    let u = unfolds(&[c]);
    let mut i = 0;
    while i < u.len() {
        v.push(u[i]);
        i += 1;
    }
    v
}

fn push_combos(items: &mut Vec<FoldItem>, chars: usize, fold: &[u32], orig: Option<&[u32]>) {
    let mut cs: Vec<Vec<u32>> = Vec::new();
    let mut k = 0;
    while k < fold.len() {
        cs.push(variants(fold[k]));
        k += 1;
    }
    let mut idx = vec![0usize; fold.len()];
    loop {
        let mut codes = Vec::new();
        let mut k = 0;
        while k < fold.len() {
            codes.push(cs[k][idx[k]]);
            k += 1;
        }
        let skip = match orig {
            Some(o) => o == codes.as_slice(),
            None => false,
        };
        if !skip {
            items.push(FoldItem { chars, codes });
        }
        let mut k = fold.len();
        loop {
            if k == 0 {
                return;
            }
            k -= 1;
            idx[k] += 1;
            if idx[k] < cs[k].len() {
                break;
            }
            idx[k] = 0;
        }
    }
}

/// Case-fold alternatives for the string starting at `s[0]` (Oniguruma semantics).
pub fn fold_codes_by_str(s: &[u32]) -> Vec<FoldItem> {
    let mut items = Vec::new();
    let orig0 = s[0];
    let buk1 = fold_of(orig0);
    let mut codes = Vec::new();
    let mut i = 0;
    while i < 3 && i < s.len() {
        match fold_of(s[i]) {
            Some(f) if f.len() == 1 => codes.push(f[0]),
            _ => codes.push(s[i]),
        }
        i += 1;
    }
    if codes.len() >= 3 {
        let u = unfolds(&codes[0..3]);
        if !u.is_empty() {
            let mut j = 0;
            while j < u.len() {
                items.push(FoldItem { chars: 3, codes: vec![u[j]] });
                j += 1;
            }
            push_combos(&mut items, 3, &codes[0..3], Some(&s[0..3]));
            return items;
        }
    }
    if codes.len() >= 2 {
        let u = unfolds(&codes[0..2]);
        if !u.is_empty() {
            let mut j = 0;
            while j < u.len() {
                items.push(FoldItem { chars: 2, codes: vec![u[j]] });
                j += 1;
            }
            push_combos(&mut items, 2, &codes[0..2], Some(&s[0..2]));
            return items;
        }
    }
    match buk1 {
        Some(f) => {
            if f.len() == 1 {
                items.push(FoldItem { chars: 1, codes: vec![f[0]] });
                let u = unfolds(&f);
                let mut j = 0;
                while j < u.len() {
                    if u[j] != orig0 {
                        items.push(FoldItem { chars: 1, codes: vec![u[j]] });
                    }
                    j += 1;
                }
            } else {
                let u = unfolds(&f);
                let mut j = 0;
                while j < u.len() {
                    if u[j] != orig0 {
                        items.push(FoldItem { chars: 1, codes: vec![u[j]] });
                    }
                    j += 1;
                }
                push_combos(&mut items, 1, &f, None);
            }
        }
        None => {
            let u = unfolds(&[orig0]);
            let mut j = 0;
            while j < u.len() {
                items.push(FoldItem { chars: 1, codes: vec![u[j]] });
                j += 1;
            }
        }
    }
    items
}

/// Appends the full case fold of `c` to `out` (Oniguruma's mbc_case_fold).
pub fn push_fold(c: u32, out: &mut Vec<u32>) {
    match fold_of(c) {
        Some(f) => {
            let mut i = 0;
            while i < f.len() {
                out.push(f[i]);
                i += 1;
            }
        }
        None => out.push(c),
    }
}

/// Grapheme_Cluster_Break type of `c` (0 = Other), from the EGCB table.
pub fn egcb_type(c: u32) -> u32 {
    let t = &tables::EGCB;
    let n = t.len() / 3;
    let mut lo = 0;
    let mut hi = n;
    while lo < hi {
        let mid = (lo + hi) / 2;
        if c > t[mid * 3 + 1] {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo < n && c >= t[lo * 3] {
        t[lo * 3 + 2]
    } else {
        0
    }
}
