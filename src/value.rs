use crate::num::{self, Number};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};

static SHORT_IDS: AtomicU32 = AtomicU32::new(0);

/// A jq value. Containers are shared and copied on write.
#[derive(Clone, Debug)]
pub enum Value {
    Null,
    False,
    True,
    Num(f64),
    /// A number that keeps its source literal, as jq 1.8 does.
    Lit(Rc<Number>),
    /// A kept literal that prints as `format_f64` does; the id tells apart copies of different parses.
    Short(num::Shape, u32, f64),
    /// A parsed JSON number kept as its token's digits (`num::Dec`): frac, sign, id, digits.
    Dec(u8, bool, u32, u64),
    Str(Rc<String>),
    /// A string of at most `TINY` bytes, kept inline.
    Tiny(u8, [u8; TINY]),
    Arr(Rc<Vec<Value>>),
    Obj(Rc<Map>),
    /// A byte string, as jaq's `tobytes` and CBOR byte strings make; its type is "string".
    Bytes(Rc<Vec<u8>>),
}

const _: () = assert!(std::mem::size_of::<Value>() == 16);

/// The longest string `Value::Tiny` holds.
pub const TINY: usize = 14;

/// An object: keys in insertion order, with an index once it grows.
#[derive(Clone, Debug, Default)]
pub struct Map {
    entries: Vec<(Rc<String>, Value)>,
    index: Option<BTreeMap<String, usize>>,
}

const INDEX_AT: usize = 12;

impl Map {
    pub fn new() -> Map {
        Map { entries: Vec::new(), index: None }
    }

    pub fn with_capacity(n: usize) -> Map {
        Map { entries: Vec::with_capacity(n), index: None }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    fn position(&self, key: &str) -> Option<usize> {
        match &self.index {
            Some(ix) => ix.get(key).copied(),
            None => {
                let mut i = 0;
                while i < self.entries.len() {
                    if self.entries[i].0.as_str() == key {
                        return Some(i);
                    }
                    i += 1;
                }
                None
            }
        }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        match self.position(key) {
            Some(i) => Some(&self.entries[i].1),
            None => None,
        }
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.position(key).is_some()
    }

    pub fn insert(&mut self, key: Rc<String>, value: Value) {
        match self.position(&key) {
            Some(i) => self.entries[i].1 = value,
            None => {
                let at = self.entries.len();
                if let Some(ix) = &mut self.index {
                    ix.insert(key.as_str().to_string(), at);
                }
                self.entries.push((key, value));
                if self.index.is_none() && self.entries.len() > INDEX_AT {
                    self.reindex();
                }
            }
        }
    }

    /// Sets the entry for string value `k`, making its `Rc` key only when the entry is new.
    pub fn set(&mut self, k: &Value, value: Value) {
        if let Value::Str(key) = k {
            self.insert(key.clone(), value);
            return;
        }
        let ks = k.as_str().unwrap_or("");
        match self.position(ks) {
            Some(i) => self.entries[i].1 = value,
            None => {
                if let Some(key) = k.rc_string() {
                    self.insert(key, value);
                }
            }
        }
    }

    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let i = self.position(key)?;
        let (_, v) = self.entries.remove(i);
        if self.index.is_some() {
            self.reindex();
        }
        Some(v)
    }

    fn reindex(&mut self) {
        let mut ix = BTreeMap::new();
        let mut i = 0;
        while i < self.entries.len() {
            ix.insert(self.entries[i].0.as_str().to_string(), i);
            i += 1;
        }
        self.index = Some(ix);
    }

    pub fn entries(&self) -> &Vec<(Rc<String>, Value)> {
        &self.entries
    }

    /// The value of entry `i`, in insertion order.
    pub fn value_at_mut(&mut self, i: usize) -> &mut Value {
        &mut self.entries[i].1
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        match self.position(key) {
            Some(i) => Some(&mut self.entries[i].1),
            None => None,
        }
    }

    /// Keys in sorted (codepoint) order.
    pub fn sorted_keys(&self) -> Vec<Rc<String>> {
        let mut keys = Vec::with_capacity(self.entries.len());
        for (k, _) in &self.entries {
            keys.push(k.clone());
        }
        keys.sort();
        keys
    }
}

impl Value {
    pub fn from_bool(b: bool) -> Value {
        if b { Value::True } else { Value::False }
    }

    pub fn str(s: &str) -> Value {
        match Value::tiny(s) {
            Some(v) => v,
            None => Value::Str(Rc::new(s.to_string())),
        }
    }

    pub fn string(s: String) -> Value {
        match Value::tiny(&s) {
            Some(v) => v,
            None => Value::Str(Rc::new(s)),
        }
    }

    /// A string kept on the heap whatever its length, so copies share one `Rc`, as program constants do.
    pub fn heap_str(s: &str) -> Value {
        Value::Str(Rc::new(s.to_string()))
    }

    /// A `Tiny` string, when `s` fits.
    pub fn tiny(s: &str) -> Option<Value> {
        if s.len() > TINY {
            return None;
        }
        let mut b = [0u8; TINY];
        b[..s.len()].copy_from_slice(s.as_bytes());
        Some(Value::Tiny(s.len() as u8, b))
    }

    /// A string value that shares `s`, or holds it inline when short.
    pub fn shared_str(s: &Rc<String>) -> Value {
        match Value::tiny(s) {
            Some(v) => v,
            None => Value::Str(s.clone()),
        }
    }

    pub fn is_string(&self) -> bool {
        matches!(self, Value::Str(_) | Value::Tiny(..))
    }

    /// The string, owned, reusing a heap string nothing else holds.
    pub fn into_string(self) -> Option<String> {
        match self {
            Value::Str(s) => Some(Rc::try_unwrap(s).unwrap_or_else(|s| s.as_str().to_string())),
            Value::Tiny(..) => self.as_str().map(|s| s.to_string()),
            _ => None,
        }
    }

    /// The string as an `Rc`, as object keys hold it.
    pub fn rc_string(&self) -> Option<Rc<String>> {
        match self {
            Value::Str(s) => Some(s.clone()),
            Value::Tiny(..) => self.as_str().map(|s| Rc::new(s.to_string())),
            _ => None,
        }
    }

    pub fn arr(v: Vec<Value>) -> Value {
        Value::Arr(Rc::new(v))
    }

    pub fn obj(m: Map) -> Value {
        Value::Obj(Rc::new(m))
    }

    pub fn num(x: f64) -> Value {
        Value::Num(x)
    }

    /// A fresh parsed literal that prints as `format_f64(x)`.
    pub fn short(x: f64, shape: num::Shape) -> Value {
        Value::Short(shape, SHORT_IDS.fetch_add(1, AtomicOrdering::Relaxed), x)
    }

    /// Reserves `n` consecutive ids for `Value::Short`s made in bulk.
    pub fn reserve_short_ids(n: u32) -> u32 {
        SHORT_IDS.fetch_add(n, AtomicOrdering::Relaxed)
    }

    /// A parsed number kept as its digits, with id `id`.
    pub fn dec(d: num::Dec, id: u32) -> Value {
        Value::Dec(d.frac, d.neg, id, d.m)
    }

    /// A `Dec` with a fresh id, as a new literal gets.
    pub fn fresh_dec(d: num::Dec) -> Value {
        Value::dec(d, SHORT_IDS.fetch_add(1, AtomicOrdering::Relaxed))
    }

    /// The digits of a `Dec` value.
    pub fn as_dec(&self) -> Option<num::Dec> {
        match self {
            Value::Dec(frac, neg, _, m) => Some(num::Dec { m: *m, frac: *frac, neg: *neg }),
            _ => None,
        }
    }

    /// Unary minus on a `Short`: jq negates literal zeros to plain `0`.
    pub fn short_negated(x: f64, shape: num::Shape) -> Value {
        Value::short(if x == 0.0 { 0.0 } else { -x }, shape)
    }

    pub fn is_truthy(&self) -> bool {
        !matches!(self, Value::Null | Value::False)
    }

    pub fn kind(&self) -> Kind {
        match self {
            Value::Null => Kind::Null,
            Value::False => Kind::False,
            Value::True => Kind::True,
            Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..) => Kind::Number,
            Value::Str(_) | Value::Tiny(..) | Value::Bytes(_) => Kind::String,
            Value::Arr(_) => Kind::Array,
            Value::Obj(_) => Kind::Object,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self.kind() {
            Kind::Null => "null",
            Kind::False | Kind::True => "boolean",
            Kind::Number => "number",
            Kind::String => "string",
            Kind::Array => "array",
            Kind::Object => "object",
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Num(x) => Some(*x),
            Value::Lit(n) => Some(n.value),
            Value::Short(_, _, x) => Some(*x),
            Value::Dec(..) => self.as_dec().map(num::dec_f64),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s.as_str()),
            // Built only from &str, so the bytes are UTF-8.
            Value::Tiny(n, b) => std::str::from_utf8(&b[..*n as usize]).ok(),
            _ => None,
        }
    }

    /// The bytes of a byte string.
    pub fn as_byte_str(&self) -> Option<&[u8]> {
        match self {
            Value::Bytes(b) => Some(b.as_slice()),
            _ => None,
        }
    }

    pub fn bytes(b: Vec<u8>) -> Value {
        Value::Bytes(Rc::new(b))
    }

    /// Drops a kept literal, as any arithmetic does.
    pub fn plain(self) -> Value {
        match self {
            Value::Lit(n) => Value::Num(n.value),
            Value::Short(_, _, x) => Value::Num(x),
            Value::Dec(frac, neg, _, m) => Value::Num(num::dec_f64(num::Dec { m, frac, neg })),
            v => v,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    Null,
    False,
    True,
    Number,
    String,
    Array,
    Object,
}

/// jq's total order on values.
pub fn compare(a: &Value, b: &Value) -> Ordering {
    let (ka, kb) = (a.kind(), b.kind());
    if ka != kb {
        return ka.cmp(&kb);
    }
    match (a, b) {
        (Value::Arr(x), Value::Arr(y)) => {
            let mut i = 0;
            while i < x.len() && i < y.len() {
                let c = compare(&x[i], &y[i]);
                if c != Ordering::Equal {
                    return c;
                }
                i += 1;
            }
            x.len().cmp(&y.len())
        }
        (Value::Obj(x), Value::Obj(y)) => {
            let kx = x.sorted_keys();
            let ky = y.sorted_keys();
            let mut i = 0;
            while i < kx.len() && i < ky.len() {
                let c = kx[i].as_bytes().cmp(ky[i].as_bytes());
                if c != Ordering::Equal {
                    return c;
                }
                i += 1;
            }
            let c = kx.len().cmp(&ky.len());
            if c != Ordering::Equal {
                return c;
            }
            for k in &kx {
                let c = compare(x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null));
                if c != Ordering::Equal {
                    return c;
                }
            }
            Ordering::Equal
        }
        _ => match ka {
            Kind::Number => compare_numbers(a, b),
            Kind::String => str_bytes(a).cmp(str_bytes(b)),
            _ => Ordering::Equal,
        },
    }
}

/// The bytes of a text or byte string; empty for other values.
pub fn str_bytes(v: &Value) -> &[u8] {
    match v {
        Value::Str(s) => s.as_bytes(),
        Value::Tiny(n, b) => &b[..*n as usize],
        Value::Bytes(b) => b.as_slice(),
        _ => &[],
    }
}

fn compare_numbers(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Dec(..), Value::Dec(..)) => num::cmp_dec(a.as_dec().unwrap_or(ZERO), b.as_dec().unwrap_or(ZERO)),
        (Value::Dec(..), Value::Lit(_) | Value::Short(..)) | (Value::Lit(_) | Value::Short(..), Value::Dec(..)) => {
            let (x, y) = (a.as_f64().unwrap_or(0.0), b.as_f64().unwrap_or(0.0));
            if x < y {
                Ordering::Less
            } else if x > y {
                Ordering::Greater
            } else {
                // Tied doubles: compare as kept literals, as jq does.
                num::compare(&literal_of(a), &literal_of(b))
            }
        }
        (Value::Lit(x), Value::Lit(y)) => num::compare(x, y),
        (Value::Lit(x), Value::Short(_, _, y)) => num::compare(x, &num::short_number(*y)),
        (Value::Short(_, _, x), Value::Lit(y)) => num::compare(&num::short_number(*x), y),
        _ => compare_f64(a.as_f64().unwrap_or(0.0), b.as_f64().unwrap_or(0.0)),
    }
}

const ZERO: num::Dec = num::Dec { m: 0, frac: 0, neg: false };

// A number with a kept literal as `Number`.
fn literal_of(v: &Value) -> num::Number {
    match v {
        Value::Lit(n) => (**n).clone(),
        Value::Short(_, _, x) => num::short_number(*x),
        Value::Dec(..) => num::dec_number(v.as_dec().unwrap_or(ZERO)),
        _ => num::from_f64(v.as_f64().unwrap_or(0.0)),
    }
}

/// jq's order on numbers without kept literals.
pub fn compare_f64(x: f64, y: f64) -> Ordering {
    // jq orders NaN below every number, itself included.
    if x.is_nan() {
        Ordering::Less
    } else if y.is_nan() {
        Ordering::Greater
    } else if x < y {
        Ordering::Less
    } else if x > y {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

pub fn equal(a: &Value, b: &Value) -> bool {
    compare(a, b) == Ordering::Equal
}
