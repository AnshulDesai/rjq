//! Native builtins, after jq's builtin.c. jq-defined builtins live in builtin.jq.

use crate::json;
use crate::num;
use crate::ops::{self, err};
use crate::regex;
use crate::time;
use crate::value::{compare, equal, str_bytes, Kind, Map, Value};
use std::cmp::Ordering;
use std::rc::Rc;

pub const BUILTIN_JQ: &str = include_str!("builtin.jq");

/// Extra jq-defined builtins that jq 1.8 compiles to bytecode.
pub const EXTRA_JQ: &str = "def not: if . then false else true end;\ndef last(f): reduce f as $x ([]; [$x]) | .[];\n";

pub enum Raise {
    Error(Value),
    Empty,
    Halt(i32, Option<Value>),
}

impl From<Value> for Raise {
    fn from(v: Value) -> Raise {
        Raise::Error(v)
    }
}

type R = Result<Value, Raise>;

/// Where `input` reads from, and what `input_filename` reports.
pub trait InputSource {
    fn next_input(&mut self) -> Option<Result<Value, Value>>;
    fn filename(&self) -> Value;
    fn line(&self) -> Value;
    /// `file:line` for error messages.
    fn position(&self) -> String;
    fn failures(&self) -> u32;
    /// Whether no input is left, reading ahead as far as needed to tell; false when unsure.
    fn finished(&mut self) -> bool {
        false
    }
}

pub struct Ctx {
    pub inputs: Option<Box<dyn InputSource>>,
    pub search_list: Vec<String>,
    pub prog_origin: Value,
    pub jq_origin: Value,
    /// `env`, read from the process on first use.
    pub env: Option<Value>,
    pub debug_out: Vec<String>,
    pub module_meta: Vec<(String, Value)>,
    /// The output flags without pretty-printing, which jq's `debug` uses.
    pub debug_style: json::Style,
    /// The output flags, which `repl` prints its results with.
    pub out_style: json::Style,
    /// How many `repl`s this run is nested in.
    pub repl_depth: usize,
    locale: Option<Rc<time::Locale>>,
    /// Recently compiled regexes by pattern and flags; jq compiles one on every call.
    regexes: Vec<(Rc<String>, String, Rc<regex::Regex>)>,
    keys: json::KeyCache,
    /// A second reference to the current input, so a big document is not freed piece by piece
    /// before exit. Dropped once the program changes the input: see `release`.
    keep: Option<Value>,
    /// The program has iterated the kept input, so its parts may be shared only through `keep`.
    kept_open: bool,
    /// The values the last `fromyaml` and the like read, kept like `keep` so they aren't freed
    /// piece by piece before exit. Dropped before anything shared is changed in place.
    pub held: Option<Value>,
    /// The last result, which nothing else holds, kept for the same reason.
    pub spare: Option<Value>,
}

impl Ctx {
    pub fn set_keep(&mut self, v: Option<Value>) {
        self.keep = v;
        self.kept_open = false;
    }

    pub fn take_keep(&mut self) -> Option<Value> {
        self.keep.take()
    }

    fn is_kept(&self, v: &Value) -> bool {
        match (v, &self.keep) {
            (Value::Arr(a), Some(Value::Arr(b))) => Rc::ptr_eq(a, b),
            (Value::Obj(a), Some(Value::Obj(b))) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Called when `.[]` starts on `v`.
    #[inline]
    pub fn opened(&mut self, v: &Value) {
        if self.keep.is_some() && !self.kept_open && self.is_kept(v) {
            self.kept_open = true;
        }
    }

    /// Called before `v` is changed in place. If `v` is the kept input, or a shared part of it,
    /// `keep` is dropped so the change, and later ones, need no copy.
    #[inline]
    pub fn release(&mut self, v: &Value) {
        if self.held.is_some() {
            self.unhold(v);
        }
        if self.keep.is_none() {
            return;
        }
        if (self.kept_open && is_shared(v)) || self.is_kept(v) {
            self.keep = None;
        }
    }

    // Out of line, as `held` is rare and `release` is inlined into the VM's hot paths.
    #[cold]
    #[inline(never)]
    fn unhold(&mut self, v: &Value) {
        if is_shared(v) {
            self.held = None;
        }
    }

    /// For a builtin that reads a part of the input which is then freed: drops `keep` so that
    /// memory can be reused. The whole input stays kept.
    pub fn release_part(&mut self, v: &Value) {
        if self.keep.is_some() && self.kept_open && is_shared(v) && !self.is_kept(v) {
            self.keep = None;
        }
    }

    pub fn new() -> Ctx {
        Ctx {
            inputs: None,
            search_list: Vec::new(),
            prog_origin: Value::Null,
            jq_origin: Value::Null,
            env: None,
            debug_out: Vec::new(),
            module_meta: Vec::new(),
            debug_style: json::Style::compact(),
            out_style: json::Style::compact(),
            repl_depth: 0,
            locale: None,
            regexes: Vec::new(),
            keys: json::KeyCache::new(),
            keep: None,
            kept_open: false,
            held: None,
            spare: None,
        }
    }

    /// The LC_TIME locale from the environment, loaded on first use.
    pub fn locale(&mut self) -> Rc<time::Locale> {
        if self.locale.is_none() {
            self.locale = Some(Rc::new(time::locale_from_env()));
        }
        match &self.locale {
            Some(l) => l.clone(),
            None => Rc::new(time::c_locale()),
        }
    }
}

pub fn env_object() -> Value {
    let mut m = Map::new();
    for (k, v) in std::env::vars_os() {
        let k = k.to_string_lossy().into_owned();
        let v = v.to_string_lossy().into_owned();
        m.insert(Rc::new(k), Value::string(v));
    }
    Value::obj(m)
}

#[derive(Clone, Copy)]
enum N {
    FromFmt,
    ToFmt,
    TextOp,
    ToBytes,
    Ilogb,
    HaltCode,
    Repl,
    JoinImpl,
    SubBegin,
    SubStep,
    SubEnd,
    SubConst,
    AsciiCase(bool),
    Match1,
    TrimStr(bool),
    Tracking,
    Plus,
    Minus,
    Multiply,
    Divide,
    Mod,
    Equal,
    NotEqual,
    Less,
    LessEq,
    Greater,
    GreaterEq,
    Negate,
    ToJson,
    FromJson,
    ToNumber,
    ToBoolean,
    ToString,
    Keys,
    KeysUnsorted,
    StartsWith,
    EndsWith,
    Split,
    Explode,
    Implode,
    StrIndices,
    Trim,
    LTrim,
    RTrim,
    SetPath,
    GetPath,
    DelPaths,
    Has,
    Contains,
    Length,
    Utf8ByteLength,
    Type,
    IsInfinite,
    IsNan,
    IsNormal,
    Infinite,
    Nan,
    Sort,
    SortByImpl,
    GroupByImpl,
    Unique,
    UniqueByImpl,
    BSearch,
    Min,
    Max,
    MinByImpl,
    MaxByImpl,
    Error,
    Format,
    Env,
    Halt,
    HaltError,
    GetSearchList,
    GetProgOrigin,
    GetJqOrigin,
    MatchImpl,
    ModuleMeta,
    Input,
    Debug,
    Stderr,
    StrPTime,
    StrFTime,
    StrFLocalTime,
    MkTime,
    GmTime,
    LocalTime,
    Now,
    InputFilename,
    InputLineNumber,
    HaveDecnum,
    HaveLiteralNumbers,
    Math1(fn(f64) -> f64),
    Math2(fn(f64, f64) -> f64),
    Math3(fn(f64, f64, f64) -> f64),
    Frexp,
    Modf,
    LGammaR,
    Significand,
    AddAll,
}

macro_rules! table {
    ($($name:expr, $n:expr => $v:expr;)*) => {
        const TABLE: &[(&str, usize, N)] = &[$(($name, $n, $v)),*];
    };
}

table! {
    "_plus", 2 => N::Plus;
    "_minus", 2 => N::Minus;
    "_multiply", 2 => N::Multiply;
    "_divide", 2 => N::Divide;
    "_mod", 2 => N::Mod;
    "_equal", 2 => N::Equal;
    "_notequal", 2 => N::NotEqual;
    "_less", 2 => N::Less;
    "_lesseq", 2 => N::LessEq;
    "_greater", 2 => N::Greater;
    "_greatereq", 2 => N::GreaterEq;
    "_negate", 0 => N::Negate;
    "tojson", 0 => N::ToJson;
    "fromjson", 0 => N::FromJson;
    "tonumber", 0 => N::ToNumber;
    "toboolean", 0 => N::ToBoolean;
    "tostring", 0 => N::ToString;
    "keys", 0 => N::Keys;
    "keys_unsorted", 0 => N::KeysUnsorted;
    "startswith", 1 => N::StartsWith;
    "endswith", 1 => N::EndsWith;
    "split", 1 => N::Split;
    "explode", 0 => N::Explode;
    "implode", 0 => N::Implode;
    "_strindices", 1 => N::StrIndices;
    "trim", 0 => N::Trim;
    "ltrim", 0 => N::LTrim;
    "rtrim", 0 => N::RTrim;
    "setpath", 2 => N::SetPath;
    "getpath", 1 => N::GetPath;
    "delpaths", 1 => N::DelPaths;
    "has", 1 => N::Has;
    "contains", 1 => N::Contains;
    "length", 0 => N::Length;
    "utf8bytelength", 0 => N::Utf8ByteLength;
    "type", 0 => N::Type;
    "isinfinite", 0 => N::IsInfinite;
    "isnan", 0 => N::IsNan;
    "isnormal", 0 => N::IsNormal;
    "infinite", 0 => N::Infinite;
    "nan", 0 => N::Nan;
    "sort", 0 => N::Sort;
    "_sort_by_impl", 1 => N::SortByImpl;
    "_group_by_impl", 1 => N::GroupByImpl;
    "unique", 0 => N::Unique;
    "_unique_by_impl", 1 => N::UniqueByImpl;
    "bsearch", 1 => N::BSearch;
    "min", 0 => N::Min;
    "max", 0 => N::Max;
    "_min_by_impl", 1 => N::MinByImpl;
    "_max_by_impl", 1 => N::MaxByImpl;
    "error", 0 => N::Error;
    "format", 1 => N::Format;
    "env", 0 => N::Env;
    "halt", 0 => N::Halt;
    "halt_error", 1 => N::HaltError;
    "get_search_list", 0 => N::GetSearchList;
    "get_prog_origin", 0 => N::GetProgOrigin;
    "get_jq_origin", 0 => N::GetJqOrigin;
    "_match_impl", 3 => N::MatchImpl;
    "modulemeta", 0 => N::ModuleMeta;
    "input", 0 => N::Input;
    "debug", 0 => N::Debug;
    "stderr", 0 => N::Stderr;
    "strptime", 1 => N::StrPTime;
    "strftime", 1 => N::StrFTime;
    "strflocaltime", 1 => N::StrFLocalTime;
    "mktime", 0 => N::MkTime;
    "gmtime", 0 => N::GmTime;
    "localtime", 0 => N::LocalTime;
    "now", 0 => N::Now;
    "input_filename", 0 => N::InputFilename;
    "input_line_number", 0 => N::InputLineNumber;
    "have_decnum", 0 => N::HaveDecnum;
    "have_literal_numbers", 0 => N::HaveLiteralNumbers;
    "acos", 0 => N::Math1(crate::num::libm::acos);
    "acosh", 0 => N::Math1(crate::num::libm::acosh);
    "asin", 0 => N::Math1(crate::num::libm::asin);
    "asinh", 0 => N::Math1(crate::num::libm::asinh);
    "atan", 0 => N::Math1(crate::num::libm::atan);
    "atanh", 0 => N::Math1(crate::num::libm::atanh);
    "cbrt", 0 => N::Math1(num::cbrt);
    "cos", 0 => N::Math1(crate::num::libm::cos);
    "cosh", 0 => N::Math1(crate::num::libm::cosh);
    "exp", 0 => N::Math1(crate::num::libm::exp);
    "exp2", 0 => N::Math1(crate::num::libm::exp2);
    "floor", 0 => N::Math1(f64::floor);
    "j0", 0 => N::Math1(num::j0);
    "j1", 0 => N::Math1(num::j1);
    "log", 0 => N::Math1(crate::num::libm::ln);
    "log10", 0 => N::Math1(crate::num::libm::log10);
    "log2", 0 => N::Math1(crate::num::libm::log2);
    "sin", 0 => N::Math1(crate::num::libm::sin);
    "sinh", 0 => N::Math1(crate::num::libm::sinh);
    "sqrt", 0 => N::Math1(f64::sqrt);
    "tan", 0 => N::Math1(crate::num::libm::tan);
    "tanh", 0 => N::Math1(crate::num::libm::tanh);
    "tgamma", 0 => N::Math1(num::tgamma);
    "y0", 0 => N::Math1(num::y0);
    "y1", 0 => N::Math1(num::y1);
    "ceil", 0 => N::Math1(f64::ceil);
    "erf", 0 => N::Math1(num::erf);
    "erfc", 0 => N::Math1(num::erfc);
    "exp10", 0 => N::Math1(num::exp10);
    "expm1", 0 => N::Math1(crate::num::libm::exp_m1);
    "fabs", 0 => N::Math1(f64::abs);
    "gamma", 0 => N::Math1(num::lgamma);
    "lgamma", 0 => N::Math1(num::lgamma);
    "log1p", 0 => N::Math1(crate::num::libm::ln_1p);
    "logb", 0 => N::Math1(num::logb);
    "nearbyint", 0 => N::Math1(num::nearbyint);
    "rint", 0 => N::Math1(num::rint);
    "round", 0 => N::Math1(num::round);
    "significand", 0 => N::Significand;
    "trunc", 0 => N::Math1(f64::trunc);
    "atan2", 2 => N::Math2(crate::num::libm::atan2);
    "hypot", 2 => N::Math2(crate::num::libm::hypot);
    "pow", 2 => N::Math2(crate::num::libm::powf);
    "remainder", 2 => N::Math2(num::remainder);
    "jn", 2 => N::Math2(num::jn);
    "yn", 2 => N::Math2(num::yn);
    "copysign", 2 => N::Math2(f64::copysign);
    "drem", 2 => N::Math2(num::drem);
    "fdim", 2 => N::Math2(num::fdim);
    "fmax", 2 => N::Math2(f64::max);
    "fmin", 2 => N::Math2(f64::min);
    "fmod", 2 => N::Math2(num::fmod);
    "nextafter", 2 => N::Math2(num::nextafter);
    "nexttoward", 2 => N::Math2(num::nexttoward);
    "scalb", 2 => N::Math2(num::scalb);
    "scalbln", 2 => N::Math2(num::scalbln);
    "ldexp", 2 => N::Math2(num::ldexp);
    "fma", 3 => N::Math3(num::fma);
    "frexp", 0 => N::Frexp;
    "modf", 0 => N::Modf;
    "lgamma_r", 0 => N::LGammaR;
    "_join_impl", 1 => N::JoinImpl;
    "_sub_begin", 2 => N::SubBegin;
    "_sub_step", 1 => N::SubStep;
    "_sub_end", 0 => N::SubEnd;
    "_sub_const", 3 => N::SubConst;
    "_ascii_case", 0 => N::AsciiCase(false);
    "_match1", 2 => N::Match1;
    "_ascii_case_up", 0 => N::AsciiCase(true);
    "_ltrimstr", 1 => N::TrimStr(true);
    "_rtrimstr", 1 => N::TrimStr(false);
    "_add", 0 => N::AddAll;
    "_tracking", 0 => N::Tracking;
    "_from", 1 => N::FromFmt;
    "_to", 1 => N::ToFmt;
    "_text", 1 => N::TextOp;
    "tobytes", 0 => N::ToBytes;
    "ilogb", 0 => N::Ilogb;
    "halt", 1 => N::HaltCode;
    "repl", 0 => N::Repl;
}

/// `_tracking`: whether a path expression is being followed, which the VM answers itself.
pub const TRACKING: usize = index_of("_tracking");

// jaq's builtins follow `_tracking`; `builtins` lists only jq's, before them.
const fn index_of(name: &str) -> usize {
    let mut i = 0;
    while i < TABLE.len() {
        let (a, b) = (TABLE[i].0.as_bytes(), name.as_bytes());
        if a.len() == b.len() {
            let mut k = 0;
            while k < a.len() && a[k] == b[k] {
                k += 1;
            }
            if k == a.len() {
                return i;
            }
        }
        i += 1;
    }
    TABLE.len()
}

pub const GETPATH: usize = 29;

pub fn lookup(name: &str, arity: usize) -> Option<usize> {
    let mut i = 0;
    while i < TABLE.len() {
        if TABLE[i].0 == name && TABLE[i].1 == arity {
            return Some(i);
        }
        i += 1;
    }
    None
}

pub fn names() -> Vec<String> {
    TABLE[..TRACKING].iter().filter(|e| !e.0.starts_with('_')).map(|e| format!("{}/{}", e.0, e.1)).collect()
}

/// A value as jq shows it inside error messages.
pub fn trunc(v: &Value) -> String {
    json::to_json_trunc(v, 15)
}

fn type_error(v: &Value, msg: &str) -> Raise {
    Raise::Error(err(format!("{} ({}) {}", v.type_name(), trunc(v), msg)))
}

fn type_error2(a: &Value, b: &Value, msg: &str) -> Raise {
    Raise::Error(err(format!("{} ({}) and {} ({}) {}", a.type_name(), trunc(a), b.type_name(), trunc(b), msg)))
}

fn msg(m: &str) -> Raise {
    Raise::Error(err(m.to_string()))
}

fn num_of(v: &Value) -> Option<f64> {
    v.as_f64()
}

// builtin.jq's join, in one pass: reduce .[] as $i (null; (if .==null then "" else .+$x end) +
// ($i | if type=="boolean" or type=="number" then tostring else .//"" end)) // "".
fn join(input: Value, sep: &Value) -> R {
    let items: Vec<Value> = match &input {
        Value::Arr(a) => a.iter().cloned().collect(),
        Value::Obj(m) => m.entries().iter().map(|(_, v)| v.clone()).collect(),
        other => return Err(msg(&format!("Cannot iterate over {} ({})", other.type_name(), json::to_json_trunc(other, 15)))),
    };
    drop(input);
    let mut acc = Value::Null;
    for item in items {
        let left = if let Value::Null = acc { Value::str("") } else { plus(acc, sep.clone())? };
        let piece = match &item {
            Value::True | Value::False | Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..) | Value::Bytes(_) => tostring(&item),
            Value::Null => Value::str(""),
            _ => item,
        };
        acc = plus(left, piece)?;
    }
    match acc {
        Value::Null | Value::False => Ok(Value::str("")),
        v => Ok(v),
    }
}

// builtin.jq's add, `reduce .[] as $x (null; . + $x)`, as one loop.
fn add_all(input: &Value) -> R {
    let mut acc = Value::Null;
    match input {
        Value::Arr(a) => {
            for x in a.iter() {
                acc = plus(acc, x.clone())?;
            }
        }
        Value::Obj(m) => {
            for (_, x) in m.entries() {
                acc = plus(acc, x.clone())?;
            }
        }
        other => return Err(msg(&format!("Cannot iterate over {} ({})", other.type_name(), json::to_json_trunc(other, 15)))),
    }
    Ok(acc)
}

// Joins two strings, appending in place when nothing else holds `a`.
fn concat(a: Value, b: &Value) -> Value {
    let y = b.as_str().unwrap_or("");
    match a {
        Value::Str(mut x) => {
            Rc::make_mut(&mut x).push_str(y);
            Value::Str(x)
        }
        a => {
            let x = a.as_str().unwrap_or("");
            let mut s = String::with_capacity(x.len() + y.len());
            s.push_str(x);
            s.push_str(y);
            Value::string(s)
        }
    }
}

pub fn plus(a: Value, b: Value) -> R {
    match (a, b) {
        (Value::Null, b) => Ok(b),
        (a, Value::Null) => Ok(a),
        (a, b) => match (&a, &b) {
            (Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..), Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..)) => Ok(Value::Num(num_of(&a).unwrap_or(0.0) + num_of(&b).unwrap_or(0.0))),
            (Value::Str(_) | Value::Tiny(..), Value::Str(_) | Value::Tiny(..)) => Ok(concat(a, &b)),
            (Value::Bytes(x), Value::Bytes(y)) => {
                let mut v = x.as_ref().clone();
                v.extend_from_slice(y);
                Ok(Value::bytes(v))
            }
            (Value::Arr(_), Value::Arr(y)) => {
                let y = y.clone();
                if let Value::Arr(mut x) = a {
                    Rc::make_mut(&mut x).extend(y.iter().cloned());
                    return Ok(Value::Arr(x));
                }
                Ok(Value::Null)
            }
            (Value::Obj(_), Value::Obj(y)) => {
                let y = y.clone();
                if let Value::Obj(mut x) = a {
                    let m = Rc::make_mut(&mut x);
                    for (k, v) in y.entries() {
                        m.insert(k.clone(), v.clone());
                    }
                    return Ok(Value::Obj(x));
                }
                Ok(Value::Null)
            }
            _ => Err(type_error2(&a, &b, "cannot be added")),
        },
    }
}

/// Evaluates a binary operator on two constants at compile time; None if it would raise.
pub fn fold_binop(name: &str, a: &Value, b: &Value) -> Option<Value> {
    let r = match name {
        "_plus" => plus(a.clone(), b.clone()),
        "_minus" => minus(a, b),
        "_multiply" => multiply(a, b),
        "_divide" => divide(a, b),
        "_mod" => modulo(a, b),
        "_equal" => Ok(Value::from_bool(equal(a, b))),
        "_notequal" => Ok(Value::from_bool(!equal(a, b))),
        "_less" => Ok(Value::from_bool(compare(a, b) == Ordering::Less)),
        "_lesseq" => Ok(Value::from_bool(compare(a, b) != Ordering::Greater)),
        "_greater" => Ok(Value::from_bool(compare(a, b) == Ordering::Greater)),
        "_greatereq" => Ok(Value::from_bool(compare(a, b) != Ordering::Less)),
        _ => return None,
    };
    r.ok()
}

fn minus(a: &Value, b: &Value) -> R {
    match (a, b) {
        (Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..), Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..)) => Ok(Value::Num(num_of(a).unwrap_or(0.0) - num_of(b).unwrap_or(0.0))),
        (Value::Arr(x), Value::Arr(y)) => {
            let mut out = Vec::new();
            for e in x.iter() {
                let mut keep = true;
                for f in y.iter() {
                    if equal(e, f) {
                        keep = false;
                        break;
                    }
                }
                if keep {
                    out.push(e.clone());
                }
            }
            Ok(Value::arr(out))
        }
        _ => Err(type_error2(a, b, "cannot be subtracted")),
    }
}

fn merge_recursive(a: &Map, b: &Map) -> Map {
    let mut out = a.clone();
    for (k, bv) in b.entries() {
        let merged = match (out.get(k), bv) {
            (Some(Value::Obj(x)), Value::Obj(y)) => Value::obj(merge_recursive(x, y)),
            _ => bv.clone(),
        };
        out.insert(k.clone(), merged);
    }
    out
}

fn multiply(a: &Value, b: &Value) -> R {
    match (a, b) {
        (Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..), Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..)) => Ok(Value::Num(num_of(a).unwrap_or(0.0) * num_of(b).unwrap_or(0.0))),
        (Value::Str(_) | Value::Tiny(..), Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..)) | (Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..), Value::Str(_) | Value::Tiny(..)) => {
            let s = if a.is_string() { a } else { b }.as_str().unwrap_or("");
            let d = if a.is_string() { num_of(b) } else { num_of(a) }.unwrap_or(0.0);
            if d < 0.0 || d.is_nan() {
                return Ok(Value::Null);
            }
            let n = if d > i32::MAX as f64 { i32::MAX as usize } else { d as usize };
            let total = s.len().saturating_mul(n);
            if total >= (i32::MAX as usize) {
                return Err(msg("Repeat string result too long"));
            }
            Ok(Value::string(s.repeat(n)))
        }
        (Value::Obj(x), Value::Obj(y)) => Ok(Value::obj(merge_recursive(x, y))),
        (Value::Bytes(s), Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..)) => {
            let d = num_of(b).unwrap_or(0.0);
            if d < 0.0 || d.is_nan() {
                return Ok(Value::Null);
            }
            let n = if d > i32::MAX as f64 { i32::MAX as usize } else { d as usize };
            if s.len().saturating_mul(n) >= (i32::MAX as usize) {
                return Err(msg("Repeat string result too long"));
            }
            Ok(Value::bytes(s.repeat(n)))
        }
        _ => Err(type_error2(a, b, "cannot be multiplied")),
    }
}

fn divide(a: &Value, b: &Value) -> R {
    match (a, b) {
        (Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..), Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..)) => {
            let d = num_of(b).unwrap_or(0.0);
            if d == 0.0 {
                return Err(type_error2(a, b, "cannot be divided because the divisor is zero"));
            }
            Ok(Value::Num(num_of(a).unwrap_or(0.0) / d))
        }
        (Value::Str(_) | Value::Tiny(..), Value::Str(_) | Value::Tiny(..)) => Ok(split_str(a.as_str().unwrap_or(""), b.as_str().unwrap_or(""))),
        _ => Err(type_error2(a, b, "cannot be divided")),
    }
}

fn dtoi(n: f64) -> i64 {
    if n < i64::MIN as f64 {
        i64::MIN
    } else if -n < i64::MIN as f64 {
        i64::MAX
    } else {
        n as i64
    }
}

fn modulo(a: &Value, b: &Value) -> R {
    match (a, b) {
        (Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..), Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..)) => {
            let (na, nb) = (num_of(a).unwrap_or(0.0), num_of(b).unwrap_or(0.0));
            if na.is_nan() || nb.is_nan() {
                return Ok(Value::Num(f64::NAN));
            }
            let bi = dtoi(nb);
            if bi == 0 {
                return Err(type_error2(a, b, "cannot be divided (remainder) because the divisor is zero"));
            }
            let r = if bi == -1 { 0 } else { dtoi(na) % bi };
            Ok(Value::Num(r as f64))
        }
        _ => Err(type_error2(a, b, "cannot be divided (remainder)")),
    }
}

/// Splits on a literal separator; an empty separator splits into characters, like jq.
pub fn split_str(s: &str, sep: &str) -> Value {
    let mut out = Vec::new();
    if s.is_empty() {
        return Value::arr(out);
    }
    if sep.is_empty() {
        for c in s.chars() {
            out.push(Value::string(c.to_string()));
        }
        return Value::arr(out);
    }
    for part in s.split(sep) {
        out.push(Value::str(part));
    }
    Value::arr(out)
}

fn negate(v: Value) -> R {
    match v {
        Value::Num(x) => Ok(Value::Num(-x)),
        Value::Lit(n) => Ok(json::number_value(num::negate(&n))),
        Value::Short(s, _, x) => Ok(Value::short_negated(x, s)),
        Value::Dec(..) => Ok(Value::fresh_dec(num::dec_negate(v.as_dec().unwrap_or(num::Dec { m: 0, frac: 0, neg: false })))),
        other => Err(type_error(&other, "cannot be negated")),
    }
}

fn is_ws(c: char) -> bool {
    matches!(c as u32, 0x09..=0x0d | 0x20 | 0x85 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000)
}

fn trim(v: &Value, left: bool, right: bool) -> R {
    let s = match v.as_str() {
        Some(s) => s,
        None => return Err(msg("trim input must be a string")),
    };
    let mut t: &str = s;
    if left {
        t = t.trim_start_matches(is_ws);
    }
    if right {
        t = t.trim_end_matches(is_ws);
    }
    if t.len() == s.len() {
        return Ok(v.clone());
    }
    Ok(Value::str(t))
}

fn explode(s: &str) -> Value {
    Value::arr(s.chars().map(|c| Value::Num(c as u32 as f64)).collect())
}

fn implode(v: &Value) -> R {
    let a = match v {
        Value::Arr(a) => a,
        _ => return Err(msg("implode input must be an array")),
    };
    let mut s = String::with_capacity(a.len());
    for n in a.iter() {
        let d = match n.as_f64() {
            Some(d) if !d.is_nan() => d,
            _ => return Err(type_error(n, "can't be imploded, unicode codepoint needs to be numeric")),
        };
        let cp = ops::to_int(d);
        let c = if cp < 0 || cp > 0x10FFFF || (0xD800..=0xDFFF).contains(&cp) { '\u{FFFD}' } else { char::from_u32(cp as u32).unwrap_or('\u{FFFD}') };
        s.push(c);
    }
    Ok(Value::string(s))
}

/// Byte offsets of each match of `needle`, as codepoint offsets like jq's _strindices.
fn strindices(h: &Value, n: &Value) -> R {
    let (hs, ns) = match (h.as_str(), n.as_str()) {
        (Some(a), Some(b)) => (a, b),
        _ => return Err(msg("_strindices requires string inputs")),
    };
    let mut out = Vec::new();
    if ns.is_empty() {
        return Ok(Value::arr(out));
    }
    let hb = hs.as_bytes();
    let nb = ns.as_bytes();
    let mut i = 0;
    let mut cp = 0usize;
    let mut last = 0usize;
    while i + nb.len() <= hb.len() {
        if &hb[i..i + nb.len()] == nb {
            cp += count_chars(&hb[last..i]);
            last = i;
            out.push(Value::Num(cp as f64));
        }
        i += 1;
    }
    Ok(Value::arr(out))
}

fn count_chars(b: &[u8]) -> usize {
    let mut n = 0;
    for &c in b {
        if c & 0xC0 != 0x80 {
            n += 1;
        }
    }
    n
}

pub fn length(v: &Value) -> R {
    match v {
        Value::Arr(a) => Ok(Value::Num(a.len() as f64)),
        Value::Obj(m) => Ok(Value::Num(m.len() as f64)),
        Value::Str(s) => Ok(Value::Num(s.chars().count() as f64)),
        Value::Tiny(..) => Ok(Value::Num(v.as_str().unwrap_or("").chars().count() as f64)),
        Value::Num(x) => Ok(Value::Num(x.abs())),
        Value::Lit(n) => Ok(json::number_value(num::abs(n))),
        Value::Short(s, _, x) => Ok(Value::short(x.abs(), *s)),
        Value::Dec(frac, _, _, m) => Ok(Value::fresh_dec(num::Dec { m: *m, frac: *frac, neg: false })),
        Value::Null => Ok(Value::Num(0.0)),
        Value::Bytes(b) => Ok(Value::Num(b.len() as f64)),
        _ => Err(type_error(v, "has no length")),
    }
}

pub fn tostring(v: &Value) -> Value {
    match v {
        Value::Str(_) | Value::Tiny(..) => v.clone(),
        Value::Bytes(b) => Value::string(json::utf8_lossy(b.to_vec())),
        _ => Value::string(json::to_json(v)),
    }
}

fn minmax(values: &Value, keys: &Value, is_min: bool) -> R {
    let (vs, ks) = match (values, keys) {
        (Value::Arr(v), Value::Arr(k)) => (v, k),
        _ => return Err(type_error2(values, keys, "cannot be iterated over")),
    };
    if vs.len() != ks.len() {
        return Err(type_error2(values, keys, "have wrong length"));
    }
    if vs.is_empty() {
        return Ok(Value::Null);
    }
    let mut ret = 0;
    let mut i = 1;
    while i < vs.len() {
        let c = compare(&ks[i], &ks[ret]);
        if (c == Ordering::Less) == is_min {
            ret = i;
        }
        i += 1;
    }
    Ok(vs[ret].clone())
}

fn sort_args(input: &Value, keys: &Value) -> Result<(Rc<Vec<Value>>, Rc<Vec<Value>>), Raise> {
    match (input, keys) {
        (Value::Arr(a), Value::Arr(k)) if a.len() == k.len() => Ok((a.clone(), k.clone())),
        _ => Err(type_error2(input, keys, "cannot be sorted, as they are not both arrays")),
    }
}

fn format(input: &Value, fmt: &Value) -> R {
    let f = match fmt.as_str() {
        Some(f) => f,
        None => return Err(type_error(fmt, "is not a valid format")),
    };
    match f {
        "json" => Ok(Value::string(json::to_json(input))),
        "text" => Ok(tostring(input)),
        "csv" | "tsv" => {
            let a = match input {
                Value::Arr(a) => a,
                _ => {
                    return Err(type_error(input, if f == "csv" { "cannot be csv-formatted, only array" } else { "cannot be tsv-formatted, only array" }));
                }
            };
            let mut line = String::new();
            let mut first = true;
            for x in a.iter() {
                if !first {
                    line.push_str(if f == "csv" { "," } else { "\t" });
                }
                first = false;
                match x {
                    Value::Null => {}
                    Value::True => line.push_str("true"),
                    Value::False => line.push_str("false"),
                    Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..) => {
                        if !x.as_f64().unwrap_or(0.0).is_nan() {
                            json::dump_number(x, &mut line);
                        }
                    }
                    // A byte string's field is its text's.
                    Value::Bytes(_) => {
                        let one = format(&Value::arr(vec![tostring(x)]), fmt)?;
                        line.push_str(one.as_str().unwrap_or(""));
                    }
                    Value::Str(_) | Value::Tiny(..) => {
                        let s = x.as_str().unwrap_or("");
                        if f == "csv" {
                            line.push('"');
                            if s.contains('"') {
                                line.push_str(&s.replace('"', "\"\""));
                            } else {
                                line.push_str(s);
                            }
                            line.push('"');
                        } else {
                            for c in s.chars() {
                                match c {
                                    '\t' => line.push_str("\\t"),
                                    '\r' => line.push_str("\\r"),
                                    '\n' => line.push_str("\\n"),
                                    '\\' => line.push_str("\\\\"),
                                    '\0' => line.push_str("\\0"),
                                    _ => line.push(c),
                                }
                            }
                        }
                    }
                    _ => return Err(type_error(x, "is not valid in a csv row")),
                }
            }
            Ok(Value::string(line))
        }
        "html" => {
            let s = tostring(input);
            let mut out = String::new();
            for c in s.as_str().unwrap_or("").chars() {
                match c {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    '\'' => out.push_str("&apos;"),
                    '"' => out.push_str("&quot;"),
                    '\0' => out.push_str("\\0"),
                    _ => out.push(c),
                }
            }
            Ok(Value::string(out))
        }
        "uri" => {
            let s = tostring(input);
            let mut out = String::new();
            for b in s.as_str().unwrap_or("").bytes() {
                if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' || b == b'~' {
                    out.push(b as char);
                } else {
                    out.push_str(&format!("%{:02X}", b));
                }
            }
            Ok(Value::string(out))
        }
        "urid" => {
            let s = tostring(input);
            let st = s.as_str().unwrap_or("");
            match uri_decode(st) {
                Some(d) => Ok(Value::string(d)),
                None => Err(type_error(&s, "is not a valid uri encoding")),
            }
        }
        "sh" => {
            let items: Vec<Value> = match input {
                Value::Arr(a) => a.as_ref().clone(),
                v => vec![v.clone()],
            };
            let mut line = String::new();
            let mut first = true;
            for x in &items {
                if !first {
                    line.push(' ');
                }
                first = false;
                match x {
                    Value::Bytes(_) => {
                        let one = format(&tostring(x), fmt)?;
                        line.push_str(one.as_str().unwrap_or(""));
                    }
                    Value::Str(_) | Value::Tiny(..) => {
                        let s = x.as_str().unwrap_or("");
                        line.push('\'');
                        line.push_str(&s.replace('\'', "'\\''"));
                        line.push('\'');
                    }
                    Value::Arr(_) | Value::Obj(_) => return Err(type_error(x, "can not be escaped for shell")),
                    _ => line.push_str(&json::to_json(x)),
                }
            }
            Ok(Value::string(line))
        }
        "base64" => {
            let s = tostring(input);
            Ok(Value::string(base64_encode(s.as_str().unwrap_or("").as_bytes())))
        }
        "base64d" => {
            let s = tostring(input);
            match base64_decode(s.as_str().unwrap_or("").as_bytes()) {
                Ok(bytes) => Ok(Value::string(json::utf8_lossy(bytes))),
                Err(m) => Err(type_error(&s, m)),
            }
        }
        "base32" => {
            let s = tostring(input);
            Ok(Value::string(base32_encode(s.as_str().unwrap_or("").as_bytes())))
        }
        "base32d" => {
            let s = tostring(input);
            match base32_decode(s.as_str().unwrap_or("").as_bytes()) {
                Some(bytes) => Ok(Value::string(json::utf8_lossy(bytes))),
                None => Err(type_error(&s, "is not valid base32 data")),
            }
        }
        _ => Err(msg(&format!("{} is not a valid format", f))),
    }
}

fn hexval(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn uri_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'%' {
            out.push(b[i]);
            i += 1;
            continue;
        }
        let hi = hexval(*b.get(i + 1)?)?;
        let lo = hexval(*b.get(i + 2)?)?;
        out.push(hi * 16 + lo);
        i += 3;
    }
    String::from_utf8(out).ok()
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < data.len() {
        let n = (data.len() - i).min(3);
        let mut code: u32 = 0;
        for j in 0..3 {
            code <<= 8;
            if j < n {
                code |= data[i + j] as u32;
            }
        }
        let mut buf = [0u8; 4];
        for j in 0..4 {
            buf[j] = B64[((code >> (18 - j * 6)) & 0x3f) as usize];
        }
        if n < 3 {
            buf[3] = b'=';
        }
        if n < 2 {
            buf[2] = b'=';
        }
        for c in buf {
            out.push(c as char);
        }
        i += 3;
    }
    out
}

fn b64_val(c: u8) -> Option<u32> {
    match c {
        b'A'..=b'Z' => Some((c - b'A') as u32),
        b'a'..=b'z' => Some((c - b'a' + 26) as u32),
        b'0'..=b'9' => Some((c - b'0' + 52) as u32),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn base64_decode(data: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut out = Vec::with_capacity(data.len() * 3 / 4 + 1);
    let mut code: u32 = 0;
    let mut n = 0;
    for &c in data {
        if c == b'=' {
            break;
        }
        let v = b64_val(c).ok_or("is not valid base64 data")?;
        code = (code << 6) | v;
        n += 1;
        if n == 4 {
            out.push((code >> 16) as u8);
            out.push((code >> 8) as u8);
            out.push(code as u8);
            n = 0;
            code = 0;
        }
    }
    match n {
        3 => {
            out.push((code >> 10) as u8);
            out.push((code >> 2) as u8);
        }
        2 => out.push((code >> 4) as u8),
        1 => return Err("trailing base64 byte found"),
        _ => {}
    }
    Ok(out)
}

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < data.len() {
        let n = (data.len() - i).min(5);
        let mut code: u64 = 0;
        for j in 0..5 {
            code <<= 8;
            if j < n {
                code |= data[i + j] as u64;
            }
        }
        let chars = match n {
            1 => 2,
            2 => 4,
            3 => 5,
            4 => 7,
            _ => 8,
        };
        for j in 0..8 {
            if j < chars {
                out.push(B32[((code >> (35 - j * 5)) & 31) as usize] as char);
            } else {
                out.push('=');
            }
        }
        i += 5;
    }
    out
}

fn base32_decode(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf: u64 = 0;
    let mut bits = 0;
    for &c in data {
        if c == b'=' {
            break;
        }
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'2'..=b'7' => c - b'2' + 26,
            _ => return None,
        } as u64;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn cached_regex(ctx: &mut Ctx, pat: &str, fl: &str) -> Result<Rc<regex::Regex>, String> {
    let mut i = 0;
    while i < ctx.regexes.len() {
        if ctx.regexes[i].0.as_str() == pat && ctx.regexes[i].1 == fl {
            return Ok(ctx.regexes[i].2.clone());
        }
        i += 1;
    }
    let r = Rc::new(regex::compile(pat, fl)?);
    if ctx.regexes.len() >= 32 {
        ctx.regexes.remove(0);
    }
    ctx.regexes.push((Rc::new(pat.to_string()), fl.to_string(), r.clone()));
    Ok(r)
}

// Checks match's arguments in jq's order, giving the subject, compiled pattern and g flag.
fn regex_args<'a>(ctx: &mut Ctx, input: &'a Value, re: &Value, flags: &Value) -> Result<(&'a str, Rc<regex::Regex>, bool), Raise> {
    let s = match input.as_str() {
        Some(s) => s,
        None => return Err(type_error(input, "cannot be matched, as it is not a string")),
    };
    let pat = match re.as_str() {
        Some(p) => p,
        None => return Err(type_error(re, "is not a string")),
    };
    let mut global = false;
    let mut fl = String::new();
    match flags {
        Value::Str(_) | Value::Tiny(..) => {
            let f = flags.as_str().unwrap_or("");
            for c in f.chars() {
                match c {
                    'g' => global = true,
                    'i' | 'x' | 'm' | 's' | 'p' | 'l' | 'n' => fl.push(c),
                    _ => return Err(msg(&format!("{} is not a valid modifier string", f))),
                }
            }
        }
        Value::Null => {}
        _ => return Err(type_error(flags, "is not a string")),
    }
    let compiled = cached_regex(ctx, pat, &fl).map_err(|e| Raise::Error(Value::string(e)))?;
    Ok((s, compiled, global))
}

fn match_impl(ctx: &mut Ctx, input: &Value, re: &Value, flags: &Value, test: &Value) -> R {
    let (s, compiled, global) = regex_args(ctx, input, re, flags)?;
    if equal(test, &Value::True) {
        let mut slots = Vec::new();
        regex::find_slots(&compiled, s, false, &mut slots).map_err(|e| Raise::Error(Value::string(e)))?;
        return Ok(Value::from_bool(!slots.is_empty()));
    }
    let found = regex::find(&compiled, s, global).map_err(|e| Raise::Error(Value::string(e)))?;
    let mut out = Vec::with_capacity(found.len());
    for m in found {
        let mut caps = Vec::with_capacity(m.captures.len());
        for c in m.captures {
            let mut cm = Map::new();
            let name = match c.name {
                Some(n) => Value::string(n),
                None => Value::Null,
            };
            let string = match c.string {
                Some(s) => Value::string(s),
                None => Value::Null,
            };
            // jq builds empty and missing captures with a different key order.
            if c.length == 0 {
                cm.insert(key("offset"), Value::Num(c.offset as f64));
                cm.insert(key("string"), string);
                cm.insert(key("length"), Value::Num(0.0));
            } else {
                cm.insert(key("offset"), Value::Num(c.offset as f64));
                cm.insert(key("length"), Value::Num(c.length as f64));
                cm.insert(key("string"), string);
            }
            cm.insert(key("name"), name);
            caps.push(Value::obj(cm));
        }
        let mut mm = Map::new();
        mm.insert(key("offset"), Value::Num(m.offset as f64));
        mm.insert(key("length"), Value::Num(m.length as f64));
        mm.insert(key("string"), Value::string(m.string));
        mm.insert(key("captures"), Value::arr(caps));
        out.push(Value::obj(mm));
    }
    Ok(Value::arr(out))
}

// The state `sub` threads through its reduce: [input, capture objects, byte spans, results, next match, end of last match].
fn sub_begin(ctx: &mut Ctx, input: &Value, re: &Value, flags: &Value) -> R {
    let (s, compiled, global) = regex_args(ctx, input, re, flags)?;
    let mut slots = Vec::new();
    regex::find_slots(&compiled, s, global, &mut slots).map_err(|e| Raise::Error(Value::string(e)))?;
    let ng = regex::groups(&compiled);
    let mut names = Vec::new();
    let mut g = 1;
    while g <= ng {
        if let Some(n) = regex::group_name(&compiled, g) {
            names.push((g, Rc::new(n.clone())));
        }
        g += 1;
    }
    let empty = Value::obj(Map::new());
    let mut caps = Vec::new();
    let mut spans = Vec::new();
    let mut i = 0;
    while i + 1 < slots.len() {
        let (ms, me) = (slots[i], slots[i + 1]);
        let (lo, hi) = if me < ms { (me, ms) } else { (ms, me) };
        spans.push(Value::Num(lo as f64));
        spans.push(Value::Num(hi as f64));
        if names.is_empty() {
            caps.push(empty.clone());
        } else {
            // Later groups with the same name win, as `{} + {(name): string}` does.
            let mut m = Map::new();
            for (g, name) in names.iter() {
                let (cs, ce) = (slots[i + 2 * g], slots[i + 2 * g + 1]);
                let v = if cs < 0 || ce < 0 || ce < cs { Value::Null } else { Value::str(&s[cs as usize..ce as usize]) };
                m.insert(name.clone(), v);
            }
            caps.push(Value::obj(m));
        }
        i += 2 * (ng + 1);
    }
    Ok(Value::arr(vec![input.clone(), Value::arr(caps), Value::arr(spans), Value::arr(Vec::new()), Value::Num(0.0), Value::Num(0.0)]))
}

// `sub` with a constant replacement, which can skip the per-match calls into the interpreter.
fn sub_const(ctx: &mut Ctx, input: &Value, re: &Value, flags: &Value, rep: &Value) -> R {
    let (s, compiled, global) = regex_args(ctx, input, re, flags)?;
    let mut slots = Vec::new();
    regex::find_slots(&compiled, s, global, &mut slots).map_err(|e| Raise::Error(Value::string(e)))?;
    if slots.is_empty() {
        return Ok(input.clone());
    }
    let step = 2 * (regex::groups(&compiled) + 1);
    let mut out = String::with_capacity(s.len());
    let mut prev = 0;
    let mut i = 0;
    while i + 1 < slots.len() {
        let (ms, me) = (slots[i] as usize, slots[i + 1] as usize);
        let (lo, hi) = if me < ms { (me, ms) } else { (ms, me) };
        let gap = if lo > prev { &s[prev..lo] } else { "" };
        match rep {
            Value::Str(_) | Value::Tiny(..) => {
                out.push_str(gap);
                out.push_str(rep.as_str().unwrap_or(""));
            }
            Value::Null => out.push_str(gap),
            _ => return Err(type_error2(&Value::str(gap), rep, "cannot be added")),
        }
        prev = hi;
        i += step;
    }
    if prev < s.len() {
        out.push_str(&s[prev..]);
    }
    Ok(Value::string(out))
}

fn sub_pos(v: &Value) -> usize {
    match v {
        Value::Num(n) | Value::Short(_, _, n) => *n as usize,
        _ => 0,
    }
}

// Adds the gap before the next match plus each replacement to the results, as jq's `.result[$ix] += $gap + $inserts[$ix]`.
fn sub_step(state: Value, inserts: &Value) -> R {
    let mut st = match state {
        Value::Arr(a) if a.len() == 6 => a,
        _ => return Err(msg("invalid sub state")),
    };
    let v = Rc::make_mut(&mut st);
    let held = v[0].clone();
    let input = match held.as_str() {
        Some(s) => s,
        None => return Err(msg("invalid sub state")),
    };
    let k = sub_pos(&v[4]);
    let prev = sub_pos(&v[5]);
    let (lo, hi) = match &v[2] {
        Value::Arr(sp) if 2 * k + 1 < sp.len() => (sub_pos(&sp[2 * k]), sub_pos(&sp[2 * k + 1])),
        _ => return Err(msg("invalid sub state")),
    };
    let gap = if lo > prev { &input[prev..lo] } else { "" };
    let ins = match inserts {
        Value::Arr(a) => a,
        _ => return Err(msg("invalid sub state")),
    };
    let mut results = match std::mem::replace(&mut v[3], Value::Null) {
        Value::Arr(r) => r,
        _ => Rc::new(Vec::new()),
    };
    let rs = Rc::make_mut(&mut results);
    let mut ix = 0;
    while ix < ins.len() {
        let piece: &str = match &ins[ix] {
            Value::Str(_) | Value::Tiny(..) => ins[ix].as_str().unwrap_or(""),
            Value::Null => "",
            other => return Err(type_error2(&Value::str(gap), other, "cannot be added")),
        };
        if ix < rs.len() {
            let mut r = std::mem::replace(&mut rs[ix], Value::Null).into_string().unwrap_or_default();
            r.push_str(gap);
            r.push_str(piece);
            rs[ix] = Value::Str(Rc::new(r));
        } else {
            let mut r = String::with_capacity(gap.len() + piece.len());
            r.push_str(gap);
            r.push_str(piece);
            rs.push(Value::Str(Rc::new(r)));
        }
        ix += 1;
    }
    v[3] = Value::Arr(results);
    v[4] = Value::Num((k + 1) as f64);
    v[5] = Value::Num(hi as f64);
    Ok(Value::Arr(st))
}

// Each result followed by the text after the last match.
fn sub_end(state: Value) -> R {
    let mut st = match state {
        Value::Arr(a) if a.len() == 6 => a,
        _ => return Err(msg("invalid sub state")),
    };
    let v = Rc::make_mut(&mut st);
    let held = v[0].clone();
    let input = match held.as_str() {
        Some(s) => s,
        None => return Err(msg("invalid sub state")),
    };
    let prev = sub_pos(&v[5]).min(input.len());
    let tail = &input[prev..];
    let mut results = match std::mem::replace(&mut v[3], Value::Null) {
        Value::Arr(r) => r,
        _ => Rc::new(Vec::new()),
    };
    for r in Rc::make_mut(&mut results).iter_mut() {
        if r.is_string() {
            let mut x = std::mem::replace(r, Value::Null).into_string().unwrap_or_default();
            x.push_str(tail);
            *r = Value::string(x);
        }
    }
    Ok(Value::Arr(results))
}

fn ascii_case(input: Value, up: bool) -> R {
    let b = match input.as_str() {
        Some(t) => t.as_bytes(),
        None => return Err(msg("explode input must be a string")),
    };
    let hit = |c: &u8| if up { c.is_ascii_lowercase() } else { c.is_ascii_uppercase() };
    if !b.iter().any(hit) {
        return Ok(input);
    }
    if let Value::Tiny(n, mut t) = input {
        if up {
            t.make_ascii_uppercase();
        } else {
            t.make_ascii_lowercase();
        }
        return Ok(Value::Tiny(n, t));
    }
    let mut s = match input {
        Value::Str(s) => s,
        _ => return Err(msg("explode input must be a string")),
    };
    let m = Rc::make_mut(&mut s);
    if up {
        m.make_ascii_uppercase();
    } else {
        m.make_ascii_lowercase();
    }
    Ok(Value::Str(s))
}

// jq's ltrimstr and rtrimstr; rtrimstr("") gives "" because jq slices with `.[:-0]`.
// A byte string and another string, which jaq's affix builtins take as bytes.
fn is_bytes_pair(a: &Value, b: &Value) -> bool {
    (matches!(a, Value::Bytes(_)) || matches!(b, Value::Bytes(_))) && a.kind() == Kind::String && b.kind() == Kind::String
}

fn trim_str(input: Value, affix: &Value, left: bool) -> R {
    if is_bytes_pair(&input, affix) {
        let (s, a) = (str_bytes(&input), str_bytes(affix));
        let cut = if left { s.starts_with(a) } else { s.ends_with(a) };
        if !cut {
            return Ok(input.clone());
        }
        let rest = if left { &s[a.len()..] } else { &s[..s.len() - a.len()] };
        return Ok(match input {
            Value::Bytes(_) => Value::bytes(rest.to_vec()),
            _ => Value::string(json::utf8_lossy(rest.to_vec())),
        });
    }
    let (s, a) = match (input.as_str(), affix.as_str()) {
        (Some(s), Some(a)) => (s, a),
        _ => return Err(msg(if left { "startswith() requires string inputs" } else { "endswith() requires string inputs" })),
    };
    if left {
        if !s.starts_with(a) || a.is_empty() {
            return Ok(input.clone());
        }
        return Ok(Value::str(&s[a.len()..]));
    }
    if !s.ends_with(a) {
        return Ok(input.clone());
    }
    if a.is_empty() {
        return Ok(Value::str(""));
    }
    Ok(Value::str(&s[..s.len() - a.len()]))
}

// The one-argument forms of match and test: a pattern, or an array of pattern and flags.
fn match1(ctx: &mut Ctx, input: &Value, val: &Value, test: &Value) -> R {
    match val {
        Value::Str(_) | Value::Tiny(..) => match_impl(ctx, input, val, &Value::Null, test),
        Value::Arr(a) if a.len() > 1 => match_impl(ctx, input, &a[0], &a[1], test),
        Value::Arr(a) if !a.is_empty() => match_impl(ctx, input, &a[0], &Value::Null, test),
        _ => Err(Raise::Error(Value::string(format!("{} not a string or array", val.type_name())))),
    }
}

pub fn key(s: &str) -> Rc<String> {
    Rc::new(s.to_string())
}

fn tm_to_value(tm: &time::Tm) -> Value {
    Value::arr(vec![
        Value::Num(tm.year as f64),
        Value::Num(tm.mon as f64),
        Value::Num(tm.mday as f64),
        Value::Num(tm.hour as f64),
        Value::Num(tm.min as f64),
        Value::Num(tm.sec),
        Value::Num(tm.wday as f64),
        Value::Num(tm.yday as f64),
    ])
}

/// jq's jv2tm: reads up to 8 numbers; `None` if one isn't a number.
fn value_to_tm(v: &Value) -> Option<time::Tm> {
    let a = match v {
        Value::Arr(a) => a,
        _ => return None,
    };
    // jq zeroes the struct tm, so a missing year is 1900.
    let mut f = [1900i64, 0, 0, 0, 0, 0, 0, 0];
    let mut sec = 0.0;
    let mut i = 0;
    while i < 8 && i < a.len() {
        let d = a[i].as_f64()?;
        if d.is_nan() {
            return None;
        }
        let d = if i == 0 { d - 1900.0 } else { d };
        let n = if d < i32::MIN as f64 { i32::MIN as i64 } else if d > i32::MAX as f64 { i32::MAX as i64 } else { d as i64 };
        f[i] = if i == 0 { n + 1900 } else { n };
        if i == 5 {
            sec = n as f64;
        }
        i += 1;
    }
    Some(time::Tm { year: f[0], mon: f[1], mday: f[2], hour: f[3], min: f[4], sec, wday: f[6], yday: f[7], gmtoff: 0, zone: "UTC".to_string() })
}

fn time_err(e: String) -> Raise {
    Raise::Error(Value::string(e))
}

fn is_shared(v: &Value) -> bool {
    match v {
        Value::Arr(a) => Rc::strong_count(a) > 1,
        Value::Obj(m) => Rc::strong_count(m) > 1,
        _ => false,
    }
}

/// Whether this builtin can change its input in place when nothing else holds it.
pub fn mutates(id: usize) -> bool {
    matches!(TABLE[id].2, N::SetPath | N::DelPaths | N::Plus)
}

/// Whether this builtin usually frees a part of its input right after, so the next values can
/// reuse that memory if `keep` lets it go.
pub fn consumes(id: usize) -> bool {
    matches!(TABLE[id].2, N::ToJson)
}

/// Whether `call2` handles this builtin.
pub fn is_binop(id: usize) -> bool {
    matches!(
        TABLE[id].2,
        N::Plus | N::Minus | N::Multiply | N::Divide | N::Mod | N::Equal | N::NotEqual | N::Less | N::LessEq | N::Greater | N::GreaterEq
    )
}

/// A two-argument operator, without building an argument list. Only for `is_binop` ids.
pub fn call2(id: usize, a: Value, b: Value) -> R {
    match TABLE[id].2 {
        N::Plus => plus(a, b),
        N::Minus => minus(&a, &b),
        N::Multiply => multiply(&a, &b),
        N::Divide => divide(&a, &b),
        N::Mod => modulo(&a, &b),
        N::Equal => Ok(Value::from_bool(equal(&a, &b))),
        N::NotEqual => Ok(Value::from_bool(!equal(&a, &b))),
        N::Less => Ok(Value::from_bool(compare(&a, &b) == Ordering::Less)),
        N::LessEq => Ok(Value::from_bool(compare(&a, &b) != Ordering::Greater)),
        N::Greater => Ok(Value::from_bool(compare(&a, &b) == Ordering::Greater)),
        N::GreaterEq => Ok(Value::from_bool(compare(&a, &b) != Ordering::Less)),
        _ => Ok(Value::Null),
    }
}

pub fn call(id: usize, ctx: &mut Ctx, input: Value, args: Vec<Value>) -> R {
    if let N::Plus = TABLE[id].2 {
        // Dropping the input first leaves `. + x` holding the only reference, so it appends in place.
        drop(input);
        let mut it = args.into_iter();
        let a = it.next().unwrap_or(Value::Null);
        let b = it.next().unwrap_or(Value::Null);
        return plus(a, b);
    }
    let null = Value::Null;
    let r0 = args.first().unwrap_or(&null);
    let r1 = args.get(1).unwrap_or(&null);
    let a0 = || args.first().cloned().unwrap_or(Value::Null);
    let a1 = || args.get(1).cloned().unwrap_or(Value::Null);
    let a2 = || args.get(2).cloned().unwrap_or(Value::Null);
    match TABLE[id].2 {
        N::FromFmt => from_held(ctx, &input, r0),
        N::ToFmt => crate::jaq::to_format(&input, r0.as_str().unwrap_or("")).map_err(|e| Raise::Error(Value::string(e))),
        N::TextOp => crate::jaq::text_op(&input, r0.as_str().unwrap_or("")).map_err(|e| Raise::Error(Value::string(e))),
        N::ToBytes => crate::jaq::to_bytes(&input).map_err(|e| Raise::Error(Value::string(e))),
        N::Ilogb => match input.as_f64() {
            Some(x) => Ok(Value::Num(crate::jaq::ilogb(x))),
            None => Err(msg(&format!("cannot use {} as number", json::to_json(&input)))),
        },
        N::HaltCode => match r0.as_f64() {
            Some(c) if c.fract() == 0.0 => Err(Raise::Halt(c as i32, None)),
            _ => Err(msg(&format!("cannot use {} as integer", json::to_json(r0)))),
        },
        N::Repl => {
            crate::jaq::repl(&input, ctx);
            Err(Raise::Empty)
        }
        N::Plus => plus(a0(), a1()),
        N::JoinImpl => join(input, r0),
        N::SubBegin => sub_begin(ctx, &input, r0, r1),
        N::SubStep => sub_step(input, r0),
        N::SubEnd => sub_end(input),
        N::SubConst => sub_const(ctx, &input, r0, r1, &a2()),
        N::AsciiCase(up) => ascii_case(input, up),
        N::Match1 => match1(ctx, &input, r0, r1),
        N::TrimStr(left) => trim_str(input, r0, left),
        N::Tracking => Ok(Value::False),
        N::Minus => minus(r0, r1),
        N::Multiply => multiply(r0, r1),
        N::Divide => divide(r0, r1),
        N::Mod => modulo(r0, r1),
        N::Equal => Ok(Value::from_bool(equal(r0, r1))),
        N::NotEqual => Ok(Value::from_bool(!equal(r0, r1))),
        N::Less => Ok(Value::from_bool(compare(r0, r1) == Ordering::Less)),
        N::LessEq => Ok(Value::from_bool(compare(r0, r1) != Ordering::Greater)),
        N::Greater => Ok(Value::from_bool(compare(r0, r1) == Ordering::Greater)),
        N::GreaterEq => Ok(Value::from_bool(compare(r0, r1) != Ordering::Less)),
        N::Negate => negate(input),
        N::ToJson => Ok(Value::string(json::to_json(&input))),
        N::FromJson => match input {
            Value::Str(s) => {
                let r = match Rc::try_unwrap(s) {
                    Ok(text) => json::parse_one_owned(text, &mut ctx.keys),
                    Err(s) => json::parse_one_keys(&s, &mut ctx.keys),
                };
                r.map_err(|e| Raise::Error(Value::string(e)))
            }
            Value::Tiny(..) => json::parse_one_keys(input.as_str().unwrap_or(""), &mut ctx.keys).map_err(|e| Raise::Error(Value::string(e))),
            _ => Err(type_error(&input, "only strings can be parsed")),
        },
        N::ToNumber => match &input {
            Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..) => Ok(input),
            Value::Str(_) | Value::Tiny(..) => match num::scan_number(input.as_str().unwrap_or("").as_bytes(), false) {
                Some(n) => Ok(json::token_value(n)),
                None => Err(type_error(&input, "cannot be parsed as a number")),
            },
            _ => Err(type_error(&input, "cannot be parsed as a number")),
        },
        N::ToBoolean => match &input {
            Value::True | Value::False => Ok(input),
            v if v.as_str() == Some("true") => Ok(Value::True),
            v if v.as_str() == Some("false") => Ok(Value::False),
            _ => Err(type_error(&input, "cannot be parsed as a boolean")),
        },
        N::ToString => Ok(tostring(&input)),
        N::Keys | N::KeysUnsorted => match &input {
            Value::Obj(_) | Value::Arr(_) => ops::keys(&input, matches!(TABLE[id].2, N::Keys)).map_err(Raise::Error),
            _ => Err(type_error(&input, "has no keys")),
        },
        N::StartsWith => match (input.as_str(), a0().as_str()) {
            (Some(a), Some(b)) => Ok(Value::from_bool(a.starts_with(b))),
            _ if is_bytes_pair(&input, r0) => Ok(Value::from_bool(str_bytes(&input).starts_with(str_bytes(r0)))),
            _ => Err(msg("startswith() requires string inputs")),
        },
        N::EndsWith => match (input.as_str(), a0().as_str()) {
            (Some(a), Some(b)) => Ok(Value::from_bool(a.ends_with(b))),
            _ if is_bytes_pair(&input, r0) => Ok(Value::from_bool(str_bytes(&input).ends_with(str_bytes(r0)))),
            _ => Err(msg("endswith() requires string inputs")),
        },
        N::Split => match (input.as_str(), a0().as_str()) {
            (Some(a), Some(b)) => Ok(split_str(a, b)),
            _ => Err(msg("split input and separator must be strings")),
        },
        N::Explode => match input.as_str() {
            Some(s) => Ok(explode(s)),
            None => Err(msg("explode input must be a string")),
        },
        N::Implode => implode(&input),
        N::StrIndices => strindices(&input, &a0()),
        N::Trim => trim(&input, true, true),
        N::LTrim => trim(&input, true, false),
        N::RTrim => trim(&input, false, true),
        N::SetPath => ops::setpath(input, &a0(), a1()).map_err(Raise::Error),
        N::GetPath => ops::getpath(&input, &a0()).map_err(Raise::Error),
        N::DelPaths => ops::delpaths(input, &a0()).map_err(Raise::Error),
        N::Has => ops::has(&input, &a0()).map_err(Raise::Error),
        N::Contains => ops::contains(&input, &a0()).map_err(Raise::Error),
        N::Length => length(&input),
        N::AddAll => add_all(&input),
        N::Utf8ByteLength => match input.as_str() {
            Some(s) => Ok(Value::Num(s.len() as f64)),
            None => Err(type_error(&input, "only strings have UTF-8 byte length")),
        },
        N::Type => Ok(Value::str(input.type_name())),
        N::IsInfinite => Ok(Value::from_bool(input.as_f64().map(|x| x.is_infinite()).unwrap_or(false))),
        N::IsNan => Ok(Value::from_bool(input.as_f64().map(|x| x.is_nan()).unwrap_or(false))),
        N::IsNormal => Ok(Value::from_bool(input.as_f64().map(|x| x.is_normal()).unwrap_or(false))),
        N::Infinite => Ok(Value::Num(f64::INFINITY)),
        N::Nan => Ok(Value::Num(f64::NAN)),
        N::Sort => match &input {
            Value::Arr(a) => {
                let mut v = a.as_ref().clone();
                ops::sort_values(&mut v);
                Ok(Value::arr(v))
            }
            _ => Err(type_error(&input, "cannot be sorted, as it is not an array")),
        },
        N::SortByImpl => {
            let (a, k) = sort_args(&input, &a0())?;
            Ok(Value::arr(ops::sort_by_keys(&a, &k)))
        }
        N::GroupByImpl => {
            let (a, k) = sort_args(&input, &a0())?;
            Ok(ops::group(&a, &k))
        }
        N::Unique => match &input {
            Value::Arr(a) => Ok(ops::unique(a, a)),
            _ => Err(type_error(&input, "cannot be sorted, as it is not an array")),
        },
        N::UniqueByImpl => {
            let (a, k) = sort_args(&input, &a0())?;
            Ok(ops::unique(&a, &k))
        }
        N::BSearch => match &input {
            Value::Arr(a) => {
                let t = a0();
                let (mut lo, mut hi) = (0usize, a.len());
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    match compare(&t, &a[mid]) {
                        Ordering::Equal => return Ok(Value::Num(mid as f64)),
                        Ordering::Less => hi = mid,
                        Ordering::Greater => lo = mid + 1,
                    }
                }
                Ok(Value::Num(-1.0 - lo as f64))
            }
            _ => Err(type_error(&input, "cannot be searched from")),
        },
        N::Min => minmax(&input, &input, true),
        N::Max => minmax(&input, &input, false),
        N::MinByImpl => minmax(&input, &a0(), true),
        N::MaxByImpl => minmax(&input, &a0(), false),
        N::Error => Err(Raise::Error(input)),
        N::Format => format(&input, &a0()),
        N::Env => {
            if ctx.env.is_none() {
                ctx.env = Some(env_object());
            }
            Ok(ctx.env.clone().unwrap_or(Value::Null))
        }
        N::Halt => Err(Raise::Halt(0, None)),
        N::HaltError => match a0().as_f64() {
            Some(code) => Err(Raise::Halt(code as i32, Some(input))),
            None => Err(type_error(&input, "halt_error/1: number required")),
        },
        N::GetSearchList => Ok(Value::arr(ctx.search_list.iter().map(|s| Value::str(s)).collect())),
        N::GetProgOrigin => Ok(ctx.prog_origin.clone()),
        N::GetJqOrigin => Ok(ctx.jq_origin.clone()),
        N::MatchImpl => match_impl(ctx, &input, &a0(), &a1(), &a2()),
        N::ModuleMeta => match input.as_str() {
            Some(name) => {
                let origin = ctx.jq_origin.as_str().unwrap_or("").to_string();
                crate::program::module_meta(name, &ctx.search_list, &origin).map_err(|e| Raise::Error(Value::string(e)))
            }
            None => Err(msg("modulemeta input module name must be a string")),
        },
        N::Input => match ctx.inputs.as_mut() {
            Some(src) => match src.next_input() {
                Some(Ok(v)) => Ok(v),
                Some(Err(e)) => Err(Raise::Error(e)),
                None => Err(msg("break")),
            },
            None => Err(msg("break")),
        },
        N::Debug => {
            let mut s = String::new();
            json::dump(&Value::arr(vec![Value::str("DEBUG:"), input.clone()]), &ctx.debug_style, &mut s);
            eprintln!("{}", s);
            Ok(input)
        }
        N::Stderr => {
            use std::io::Write;
            // jq 1.7+ writes strings raw and everything else as compact JSON.
            let s = match input.as_str() {
                Some(t) => t.to_string(),
                None => json::to_json(&input),
            };
            let _ = std::io::stderr().write_all(s.as_bytes());
            Ok(input)
        }
        N::StrPTime => match (input.as_str(), a0().as_str()) {
            (Some(s), Some(f)) => {
                let tm = time::strptime(s, f, &ctx.locale()).map_err(time_err)?;
                Ok(tm_to_value(&tm))
            }
            _ => Err(msg("strptime/1 requires string inputs and arguments")),
        },
        N::StrFTime | N::StrFLocalTime => {
            let local = matches!(TABLE[id].2, N::StrFLocalTime);
            let name = if local { "strflocaltime" } else { "strftime" };
            let tm = match &input {
                Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..) => {
                    let t = input.as_f64().unwrap_or(0.0);
                    if local { time::localtime(t) } else { time::gmtime(t) }.map_err(time_err)?
                }
                Value::Arr(_) if !a0().is_string() => {
                    return Err(msg(&format!("{}/1 requires a string format", name)));
                }
                Value::Arr(_) => match value_to_tm(&input) {
                    Some(tm) => {
                        let t = time::mktime(&tm).map_err(time_err)?;
                        if local { time::localtime(t) } else { time::gmtime(t) }.map_err(time_err)?
                    }
                    None => return Err(msg(&format!("{}/1 requires parsed datetime inputs", name))),
                },
                _ => return Err(msg(&format!("{}/1 requires parsed datetime inputs", name))),
            };
            let fv = a0();
            let f = match fv.as_str() {
                Some(f) => f,
                None => return Err(msg(&format!("{}/1 requires a string format", name))),
            };
            let loc = ctx.locale();
            let out = if local { time::strflocaltime(&tm, &f, &loc) } else { time::strftime(&tm, &f, &loc) }.map_err(time_err)?;
            Ok(Value::string(out))
        }
        N::MkTime => match &input {
            Value::Arr(_) => match value_to_tm(&input) {
                Some(tm) => Ok(Value::Num(time::mktime(&tm).map_err(time_err)?)),
                None => Err(msg("mktime requires parsed datetime inputs")),
            },
            _ => Err(msg("mktime requires array inputs")),
        },
        N::GmTime | N::LocalTime => match input.as_f64() {
            Some(t) => {
                let local = matches!(TABLE[id].2, N::LocalTime);
                let tm = if local { time::localtime(t) } else { time::gmtime(t) }.map_err(time_err)?;
                Ok(tm_to_value(&tm))
            }
            None => Err(msg(if matches!(TABLE[id].2, N::LocalTime) { "localtime() requires numeric inputs" } else { "gmtime() requires numeric inputs" })),
        },
        N::Now => Ok(Value::Num(time::now())),
        N::InputFilename => Ok(match &ctx.inputs {
            Some(src) => src.filename(),
            None => Value::Null,
        }),
        N::InputLineNumber => Ok(match &ctx.inputs {
            Some(src) => src.line(),
            None => Value::Num(0.0),
        }),
        N::HaveDecnum => Ok(Value::True),
        N::HaveLiteralNumbers => Ok(Value::True),
        N::Math1(f) => match input.as_f64() {
            Some(x) => Ok(Value::Num(f(x))),
            None => Err(type_error(&input, "number required")),
        },
        N::Significand => match input.as_f64() {
            Some(x) => Ok(Value::Num(num::significand(x))),
            None => Err(type_error(&input, "number required")),
        },
        N::Math2(f) => {
            let (x, y) = (a0(), a1());
            match (x.as_f64(), y.as_f64()) {
                (Some(a), Some(b)) => Ok(Value::Num(f(a, b))),
                (None, _) => Err(type_error(&x, "number required")),
                _ => Err(type_error(&y, "number required")),
            }
        }
        N::Math3(f) => {
            let (x, y, z) = (a0(), a1(), a2());
            match (x.as_f64(), y.as_f64(), z.as_f64()) {
                (Some(a), Some(b), Some(c)) => Ok(Value::Num(f(a, b, c))),
                (None, _, _) => Err(type_error(&x, "number required")),
                (_, None, _) => Err(type_error(&y, "number required")),
                _ => Err(type_error(&z, "number required")),
            }
        }
        N::Frexp => match input.as_f64() {
            Some(x) => {
                let (m, e) = num::frexp(x);
                Ok(Value::arr(vec![Value::Num(m), Value::Num(e as f64)]))
            }
            None => Err(type_error(&input, "number required")),
        },
        N::Modf => match input.as_f64() {
            Some(x) => {
                let (f, i) = num::modf(x);
                Ok(Value::arr(vec![Value::Num(f), Value::Num(i)]))
            }
            None => Err(type_error(&input, "number required")),
        },
        N::LGammaR => match input.as_f64() {
            Some(x) => {
                let (v, sign) = num::lgamma_r(x);
                Ok(Value::arr(vec![Value::Num(v), Value::Num(sign)]))
            }
            None => Err(type_error(&input, "number required")),
        },
    }
}

// `_from`, keeping what it read in `ctx.held`; the last read is dropped first, so only one is kept.
#[inline(never)]
fn from_held(ctx: &mut Ctx, input: &Value, name: &Value) -> R {
    ctx.held = None;
    let r = crate::jaq::from_format(input, name.as_str().unwrap_or("")).map_err(|e| Raise::Error(Value::string(e)))?;
    if let Value::Arr(a) = &r {
        ctx.held = a.first().cloned();
    }
    Ok(r)
}

pub fn kind_of(v: &Value) -> Kind {
    v.kind()
}
