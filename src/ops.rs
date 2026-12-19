//! Indexing, paths and sorting, after jq's jv_aux.c.

use crate::value::{compare, equal, Map, Value};
use std::cmp::Ordering;
use std::rc::Rc;

pub type R = Result<Value, Value>;

pub fn err(msg: String) -> Value {
    Value::string(msg)
}

fn kind_name(v: &Value) -> &'static str {
    v.type_name()
}

/// Converts an index the way C's `(int)` cast of a clamped double does.
pub fn to_int(d: f64) -> i64 {
    let d = if d < i32::MIN as f64 { i32::MIN as f64 } else if d > i32::MAX as f64 { i32::MAX as f64 } else { d };
    d as i64
}

/// Resolves `{start, end}` against a length, like jq's parse_slice.
pub fn parse_slice(len: usize, slice: &Map) -> Result<(usize, usize), Value> {
    let len_f = len as f64;
    // A missing key is jq's invalid value, which fails the number check below; only null defaults.
    let bad = || err("Array/string slice indices must be integers".to_string());
    let start_v = slice.get("start").cloned().ok_or_else(bad)?;
    let end_v = slice.get("end").cloned().ok_or_else(bad)?;
    let start_v = if let Value::Null = start_v { Value::Num(0.0) } else { start_v };
    let end_v = if let Value::Null = end_v { Value::Num(len_f) } else { end_v };
    let (mut ds, mut de) = match (start_v.as_f64(), end_v.as_f64()) {
        (Some(a), Some(b)) => (a, b),
        _ => return Err(err("Array/string slice indices must be integers".to_string())),
    };
    if ds.is_nan() {
        ds = 0.0;
    }
    if ds < 0.0 {
        ds += len_f;
    }
    if ds < 0.0 {
        ds = 0.0;
    }
    if ds > len_f {
        ds = len_f;
    }
    let start = if ds > i32::MAX as f64 { i32::MAX as i64 } else { ds as i64 };
    if de.is_nan() {
        de = len_f;
    }
    if de < 0.0 {
        de += len_f;
    }
    if de < 0.0 {
        de = start as f64;
    }
    let mut end = if de > i32::MAX as f64 { i32::MAX as i64 } else { de as i64 };
    if end > len as i64 {
        end = len as i64;
    }
    if end < len as i64 && (end as f64) < de {
        end += 1;
    }
    if end < start {
        end = start;
    }
    Ok((start as usize, end as usize))
}

pub fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// Substring by codepoint offsets.
pub fn str_slice(s: &str, start: usize, end: usize) -> String {
    let mut out = String::new();
    let mut i = 0;
    for c in s.chars() {
        if i >= end {
            break;
        }
        if i >= start {
            out.push(c);
        }
        i += 1;
    }
    out
}

pub fn get(t: &Value, k: &Value) -> R {
    match (t, k) {
        (Value::Obj(m), Value::Str(_) | Value::Tiny(..)) => Ok(m.get(k.as_str().unwrap_or("")).cloned().unwrap_or(Value::Null)),
        (Value::Arr(a), Value::Num(_)) | (Value::Arr(a), Value::Lit(_)) | (Value::Arr(a), Value::Short(..)) | (Value::Arr(a), Value::Dec(..)) => {
            let d = k.as_f64().unwrap_or(0.0);
            if d.is_nan() {
                return Ok(Value::Null);
            }
            let mut idx = to_int(d);
            if idx < 0 {
                idx += a.len() as i64;
            }
            if idx < 0 || idx as usize >= a.len() {
                return Ok(Value::Null);
            }
            Ok(a[idx as usize].clone())
        }
        (Value::Arr(a), Value::Obj(sl)) => {
            let (s, e) = parse_slice(a.len(), sl)?;
            Ok(Value::arr(a[s..e].to_vec()))
        }
        (Value::Str(_) | Value::Tiny(..), Value::Obj(sl)) => {
            let st = t.as_str().unwrap_or("");
            let (s, e) = parse_slice(char_len(st), sl)?;
            Ok(Value::string(str_slice(st, s, e)))
        }
        (Value::Arr(a), Value::Arr(b)) => Ok(indexes(a, b)),
        (Value::Bytes(b), Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..)) => {
            let d = k.as_f64().unwrap_or(0.0);
            let mut idx = if d.is_nan() { -1 } else { to_int(d) };
            if idx < 0 && !d.is_nan() {
                idx += b.len() as i64;
            }
            if idx < 0 || idx as usize >= b.len() {
                return Ok(Value::Null);
            }
            Ok(Value::Num(b[idx as usize] as f64))
        }
        (Value::Bytes(b), Value::Obj(sl)) => {
            let (s, e) = parse_slice(b.len(), sl)?;
            Ok(Value::bytes(b[s..e].to_vec()))
        }
        (Value::Obj(m), Value::Bytes(b)) => Ok(m.get(&crate::json::utf8_lossy(b.to_vec())).cloned().unwrap_or(Value::Null)),
        (Value::Null, Value::Bytes(_)) => Ok(Value::Null),
        (Value::Null, Value::Str(_) | Value::Tiny(..)) | (Value::Null, Value::Num(_)) | (Value::Null, Value::Lit(_)) | (Value::Null, Value::Short(..)) | (Value::Null, Value::Dec(..)) | (Value::Null, Value::Obj(_)) => Ok(Value::Null),
        _ => {
            if let Some(s) = k.as_str() {
                if s.len() < 30 {
                    return Err(err(format!("Cannot index {} with string \"{}\"", kind_name(t), s)));
                }
            }
            Err(err(format!("Cannot index {} with {}", kind_name(t), kind_name(k))))
        }
    }
}

pub fn indexes(a: &[Value], b: &[Value]) -> Value {
    let mut res = Vec::new();
    if b.is_empty() {
        return Value::arr(res);
    }
    let mut ai = 0;
    while ai < a.len() {
        let mut ok = true;
        let mut bi = 0;
        while bi < b.len() {
            if ai + bi >= a.len() || !equal(&a[ai + bi], &b[bi]) {
                ok = false;
                break;
            }
            bi += 1;
        }
        if ok {
            res.push(Value::Num(ai as f64));
        }
        ai += 1;
    }
    Value::arr(res)
}

const MAX_INDEX: i64 = (i32::MAX >> 2) as i64;

pub fn array_set(mut a: Rc<Vec<Value>>, idx: i64, v: Value) -> R {
    let len = a.len() as i64;
    let idx = if idx < 0 { len + idx } else { idx };
    if idx < 0 {
        return Err(err("Out of bounds negative array index".to_string()));
    }
    if idx > MAX_INDEX {
        return Err(err("Array index too large".to_string()));
    }
    let vec = Rc::make_mut(&mut a);
    let i = idx as usize;
    if i >= vec.len() {
        vec.resize(i + 1, Value::Null);
    }
    vec[i] = v;
    Ok(Value::Arr(a))
}

pub fn set(t: Value, k: &Value, v: Value) -> R {
    let isnull = matches!(t, Value::Null);
    match k {
        Value::Str(_) | Value::Tiny(..) if isnull || matches!(t, Value::Obj(_)) => {
            let mut m = match t {
                Value::Obj(m) => m,
                _ => Rc::new(Map::new()),
            };
            Rc::make_mut(&mut m).set(k, v);
            Ok(Value::Obj(m))
        }
        Value::Bytes(b) if isnull || matches!(t, Value::Obj(_)) => {
            let key = Value::string(crate::json::utf8_lossy(b.to_vec()));
            set(t, &key, v)
        }
        Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..) if isnull || matches!(t, Value::Arr(_)) => {
            let d = k.as_f64().unwrap_or(0.0);
            if d.is_nan() {
                return Err(err("Cannot set array element at NaN index".to_string()));
            }
            let a = match t {
                Value::Arr(a) => a,
                _ => Rc::new(Vec::new()),
            };
            array_set(a, to_int(d), v)
        }
        Value::Obj(sl) if isnull || matches!(t, Value::Arr(_)) => {
            let mut a = match t {
                Value::Arr(a) => a,
                _ => Rc::new(Vec::new()),
            };
            let (s, e) = parse_slice(a.len(), sl)?;
            match v {
                Value::Arr(ins) => {
                    let vec = Rc::make_mut(&mut a);
                    let tail: Vec<Value> = vec.split_off(e);
                    vec.truncate(s);
                    vec.extend(ins.iter().cloned());
                    vec.extend(tail);
                    Ok(Value::Arr(a))
                }
                _ => Err(err("A slice of an array can only be assigned another array".to_string())),
            }
        }
        Value::Obj(_) if t.is_string() => Err(err("Cannot update string slices".to_string())),
        _ => Err(err(format!("Cannot update field at {} index of {}", kind_name(k), kind_name(&t)))),
    }
}

pub fn has(t: &Value, k: &Value) -> R {
    match (t, k) {
        (Value::Null, _) => Ok(Value::False),
        (Value::Obj(m), Value::Str(_) | Value::Tiny(..)) => Ok(Value::from_bool(m.contains_key(k.as_str().unwrap_or("")))),
        (Value::Arr(a), Value::Num(_)) | (Value::Arr(a), Value::Lit(_)) | (Value::Arr(a), Value::Short(..)) | (Value::Arr(a), Value::Dec(..)) => {
            let d = k.as_f64().unwrap_or(0.0);
            if d.is_nan() {
                return Ok(Value::False);
            }
            let i = d as i64;
            Ok(Value::from_bool(i >= 0 && (i as usize) < a.len()))
        }
        (Value::Bytes(b), Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..)) => {
            let d = k.as_f64().unwrap_or(-1.0);
            Ok(Value::from_bool(d >= 0.0 && (d as usize) < b.len()))
        }
        (Value::Obj(m), Value::Bytes(b)) => Ok(Value::from_bool(m.contains_key(&crate::json::utf8_lossy(b.to_vec())))),
        _ => Err(err(format!("Cannot check whether {} has a {} key", kind_name(t), kind_name(k)))),
    }
}

fn dels(t: Value, keys: &[Value]) -> R {
    if keys.is_empty() {
        return Ok(t);
    }
    match t {
        Value::Null => Ok(Value::Null),
        Value::Arr(a) => {
            let len = a.len();
            let mut del = vec![false; len];
            for key in keys {
                match key {
                    Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..) => {
                        let mut i = key.as_f64().unwrap_or(0.0) as i64;
                        if i < 0 {
                            i += len as i64;
                        }
                        if i >= 0 && (i as usize) < len {
                            del[i as usize] = true;
                        }
                    }
                    Value::Obj(sl) => {
                        let (s, e) = parse_slice(len, sl)?;
                        let mut i = s;
                        while i < e {
                            del[i] = true;
                            i += 1;
                        }
                    }
                    _ => return Err(err(format!("Cannot delete {} element of array", kind_name(key)))),
                }
            }
            let mut out = Vec::with_capacity(len);
            let mut i = 0;
            while i < len {
                if !del[i] {
                    out.push(a[i].clone());
                }
                i += 1;
            }
            Ok(Value::arr(out))
        }
        Value::Obj(mut m) => {
            for key in keys {
                match key.as_str() {
                    Some(s) => {
                        Rc::make_mut(&mut m).remove(s);
                    }
                    _ => return Err(err(format!("Cannot delete {} field of object", kind_name(key)))),
                }
            }
            Ok(Value::Obj(m))
        }
        other => Err(err(format!("Cannot delete fields from {}", kind_name(&other)))),
    }
}

pub fn getpath(root: &Value, path: &Value) -> R {
    let p = match path {
        Value::Arr(p) => p,
        _ => return Err(err("Path must be specified as an array".to_string())),
    };
    let mut cur = root.clone();
    for k in p.iter() {
        if let Value::Null = cur {
            return Ok(Value::Null);
        }
        cur = get(&cur, k)?;
    }
    Ok(cur)
}

/// Sets a value at a path, mutating in place where nothing else shares the data.
pub fn setpath(root: Value, path: &Value, v: Value) -> R {
    let p = match path {
        Value::Arr(p) => p.clone(),
        _ => return Err(err("Path must be specified as an array".to_string())),
    };
    setpath_from(root, &p, 0, v)
}

fn setpath_from(root: Value, p: &[Value], i: usize, v: Value) -> R {
    if i == p.len() {
        return Ok(v);
    }
    let key = &p[i];
    if let Value::Obj(_) = key {
        let sub = get(&root, key)?;
        let newsub = setpath_from(sub, p, i + 1, v)?;
        return set(root, key, newsub);
    }
    let sub = get(&root, key)?;
    // Clear the slot first so the child is uniquely owned and can change in place.
    let root = set(root, key, Value::Null)?;
    let newsub = setpath_from(sub, p, i + 1, v)?;
    set(root, key, newsub)
}

pub fn delpaths(root: Value, paths: &Value) -> R {
    let ps = match paths {
        Value::Arr(p) => p,
        _ => return Err(err("Paths must be specified as an array".to_string())),
    };
    let mut sorted: Vec<Value> = ps.as_ref().clone();
    sort_values(&mut sorted);
    for e in &sorted {
        if !matches!(e, Value::Arr(_)) {
            return Err(err(format!("Path must be specified as array, not {}", kind_name(e))));
        }
    }
    if sorted.is_empty() {
        return Ok(root);
    }
    if let Value::Arr(first) = &sorted[0] {
        if first.is_empty() {
            return Ok(Value::Null);
        }
    }
    let mut refs: Vec<&Vec<Value>> = Vec::with_capacity(sorted.len());
    for v in &sorted {
        if let Value::Arr(a) = v {
            refs.push(a.as_ref());
        }
    }
    delpaths_sorted(root, &refs, 0)
}

fn delpaths_sorted(mut object: Value, paths: &[&Vec<Value>], start: usize) -> R {
    let mut delkeys = Vec::new();
    let mut i = 0;
    while i < paths.len() {
        let mut j = i;
        let delkey = paths[i].len() == start + 1;
        let key = paths[i][start].clone();
        while j < paths.len() && equal(&key, &paths[j][start]) {
            j += 1;
        }
        if delkey {
            delkeys.push(key);
        } else {
            let sub = get(&object, &key)?;
            if !matches!(sub, Value::Null) {
                let newsub = delpaths_sorted(sub, &paths[i..j], start + 1)?;
                object = set(object, &key, newsub)?;
            }
        }
        i = j;
    }
    dels(object, &delkeys)
}

pub fn keys(v: &Value, sorted: bool) -> R {
    match v {
        Value::Obj(m) => {
            let ks = if sorted { m.sorted_keys() } else { m.entries().iter().map(|e| e.0.clone()).collect() };
            Ok(Value::arr(ks.into_iter().map(Value::Str).collect()))
        }
        Value::Arr(a) => Ok(Value::arr((0..a.len()).map(|i| Value::Num(i as f64)).collect())),
        _ => Err(err(format!("{} ({}) has no keys", kind_name(v), crate::json::to_json_trunc(v, 15)))),
    }
}

pub fn sort_values(v: &mut Vec<Value>) {
    let order = sorted_order(&SortKeys::new(v));
    let mut out = Vec::with_capacity(v.len());
    for i in order {
        out.push(std::mem::replace(&mut v[i], Value::Null));
    }
    *v = out;
}

/// Sort keys in the cheapest form that compares the same: one-element arrays unwrapped, then all
/// strings or all plain doubles when they are.
enum SortKeys<'a> {
    Strs(Vec<&'a [u8]>),
    /// Doubles, and the keys themselves when some `Dec`s can tie with other digits and need an exact look.
    Nums(Vec<f64>, Option<(&'a [Value], bool)>),
    Any(Vec<&'a Value>),
}

impl<'a> SortKeys<'a> {
    fn new(keys: &'a [Value]) -> SortKeys<'a> {
        let mut single = true;
        for k in keys {
            if !matches!(k, Value::Arr(a) if a.len() == 1) {
                single = false;
                break;
            }
        }
        let mut inner: Vec<&Value> = Vec::with_capacity(keys.len());
        let (mut strs, mut nums, mut decs) = (true, true, false);
        for k in keys {
            let k = match k {
                Value::Arr(a) if single => &a[0],
                _ => k,
            };
            strs &= k.is_string();
            nums &= matches!(k, Value::Num(_) | Value::Short(..) | Value::Dec(..));
            decs |= matches!(k.as_dec(), Some(d) if !crate::num::dec_plain_order(d));
            inner.push(k);
        }
        if strs {
            let mut v = Vec::with_capacity(inner.len());
            for k in &inner {
                v.push(k.as_str().unwrap_or("").as_bytes());
            }
            SortKeys::Strs(v)
        } else if nums {
            let mut v = Vec::with_capacity(inner.len());
            for k in &inner {
                v.push(k.as_f64().unwrap_or(0.0));
            }
            SortKeys::Nums(v, if decs { Some((keys, single)) } else { None })
        } else {
            SortKeys::Any(inner)
        }
    }

    fn len(&self) -> usize {
        match self {
            SortKeys::Strs(v) => v.len(),
            SortKeys::Nums(v, _) => v.len(),
            SortKeys::Any(v) => v.len(),
        }
    }

    fn cmp(&self, i: usize, j: usize) -> Ordering {
        match self {
            SortKeys::Strs(v) => v[i].cmp(v[j]),
            SortKeys::Nums(v, exact) => {
                let c = crate::value::compare_f64(v[i], v[j]);
                match exact {
                    Some((keys, single)) if c == Ordering::Equal => {
                        let (a, b) = (sort_key(keys, *single, i), sort_key(keys, *single, j));
                        // Same digits are the same number; only other ties need the exact order.
                        match (a.as_dec(), b.as_dec()) {
                            (Some(x), Some(y)) if x == y => Ordering::Equal,
                            _ => compare(a, b),
                        }
                    }
                    _ => c,
                }
            }
            SortKeys::Any(v) => compare(v[i], v[j]),
        }
    }
}

fn sort_key(keys: &[Value], single: bool, i: usize) -> &Value {
    match &keys[i] {
        Value::Arr(a) if single => &a[0],
        k => k,
    }
}

// glibc 2.34's qsort (msort): top-down merge, left first unless it compares greater. NaN makes jq's
// order inconsistent, so only this exact merge gives jq's results.
fn sorted_order(keys: &SortKeys) -> Vec<usize> {
    let n = keys.len();
    let mut order: Vec<usize> = Vec::with_capacity(n);
    for i in 0..n {
        order.push(i);
    }
    let mut tmp = vec![0usize; n];
    msort(&mut order, &mut tmp, keys);
    order
}

fn msort(v: &mut [usize], tmp: &mut [usize], keys: &SortKeys) {
    let n = v.len();
    if n <= 1 {
        return;
    }
    let n1 = n / 2;
    {
        let (l, r) = v.split_at_mut(n1);
        let (tl, tr) = tmp.split_at_mut(n1);
        msort(l, tl, keys);
        msort(r, tr, keys);
    }
    let (mut i, mut j, mut k) = (0, n1, 0);
    while i < n1 && j < n {
        if keys.cmp(v[i], v[j]) != Ordering::Greater {
            tmp[k] = v[i];
            i += 1;
        } else {
            tmp[k] = v[j];
            j += 1;
        }
        k += 1;
    }
    while i < n1 {
        tmp[k] = v[i];
        i += 1;
        k += 1;
    }
    while j < n {
        tmp[k] = v[j];
        j += 1;
        k += 1;
    }
    v.copy_from_slice(&tmp[..n]);
}

/// Stable sort of items by their keys, as jq's sort_items.
pub fn sort_by_keys(items: &[Value], keys: &[Value]) -> Vec<Value> {
    let n = items.len().min(keys.len());
    let order = sorted_order(&SortKeys::new(&keys[..n]));
    let mut out = Vec::with_capacity(n);
    for i in order {
        out.push(items[i].clone());
    }
    out
}

pub fn group(items: &[Value], keys: &[Value]) -> Value {
    let n = items.len().min(keys.len());
    let sk = SortKeys::new(&keys[..n]);
    let order = sorted_order(&sk);
    let mut out = Vec::new();
    let mut cur: Vec<Value> = Vec::new();
    let mut first: Option<usize> = None;
    for i in order {
        let same = match first {
            Some(f) => sk.cmp(f, i) == Ordering::Equal,
            None => false,
        };
        if !same && first.is_some() {
            out.push(Value::arr(std::mem::take(&mut cur)));
        }
        if !same {
            first = Some(i);
        }
        cur.push(items[i].clone());
    }
    if first.is_some() {
        out.push(Value::arr(cur));
    }
    Value::arr(out)
}

pub fn unique(items: &[Value], keys: &[Value]) -> Value {
    let n = items.len().min(keys.len());
    let sk = SortKeys::new(&keys[..n]);
    let order = sorted_order(&sk);
    let mut out = Vec::new();
    let mut first: Option<usize> = None;
    for i in order {
        let same = match first {
            Some(f) => sk.cmp(f, i) == Ordering::Equal,
            None => false,
        };
        if !same {
            first = Some(i);
            out.push(items[i].clone());
        }
    }
    Value::arr(out)
}

/// jq's `contains`: substring for strings, recursive subset for containers.
pub fn contains(a: &Value, b: &Value) -> R {
    if a.kind() == b.kind() {
        return Ok(Value::from_bool(contains_inner(a, b)));
    }
    Err(err(format!(
        "{} ({}) and {} ({}) cannot have their containment checked",
        kind_name(a),
        crate::json::to_json_trunc(a, 15),
        kind_name(b),
        crate::json::to_json_trunc(b, 15)
    )))
}

fn contains_inner(a: &Value, b: &Value) -> bool {
    if a.kind() != b.kind() {
        return false;
    }
    match (a, b) {
        (Value::Obj(ma), Value::Obj(mb)) => {
            for (k, bv) in mb.entries() {
                match ma.get(k) {
                    Some(av) => {
                        if !contains_inner(av, bv) {
                            return false;
                        }
                    }
                    None => return false,
                }
            }
            true
        }
        (Value::Arr(aa), Value::Arr(ba)) => {
            for bv in ba.iter() {
                let mut found = false;
                for av in aa.iter() {
                    if contains_inner(av, bv) {
                        found = true;
                        break;
                    }
                }
                if !found {
                    return false;
                }
            }
            true
        }
        (Value::Str(_) | Value::Tiny(..), Value::Str(_) | Value::Tiny(..)) => memmem(a.as_str().unwrap_or("").as_bytes(), b.as_str().unwrap_or("").as_bytes()),
        (Value::Bytes(_), _) | (_, Value::Bytes(_)) => memmem(crate::value::str_bytes(a), crate::value::str_bytes(b)),
        _ => equal(a, b),
    }
}

fn memmem(h: &[u8], n: &[u8]) -> bool {
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    let mut i = 0;
    while i + n.len() <= h.len() {
        if &h[i..i + n.len()] == n {
            return true;
        }
        i += 1;
    }
    false
}

pub fn cmp_values(a: &Value, b: &Value) -> Ordering {
    compare(a, b)
}
