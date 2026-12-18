use super::unicode;

pub const OPT_IGNORECASE: u32 = 1;
pub const OPT_EXTEND: u32 = 2;
/// Oniguruma's MULTILINE: '.' also matches a newline.
pub const OPT_MULTILINE: u32 = 4;
/// Oniguruma's SINGLELINE: '^' and '$' anchor at the buffer, not at lines.
pub const OPT_SINGLELINE: u32 = 8;
pub const OPT_FIND_LONGEST: u32 = 16;
pub const OPT_FIND_NOT_EMPTY: u32 = 32;

const MAX_REPEAT: i64 = 100000;
const MAX_BACKREF: i64 = 1000;
const PARSE_DEPTH_LIMIT: usize = 4096;
/// Repeat upper bound meaning "no limit".
pub const INF: i64 = -1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    BeginBuf,
    BeginLine,
    EndBuf,
    SemiEndBuf,
    EndLine,
    BeginPosition,
    WordBoundary,
    NoWordBoundary,
    SegBoundary,
    NoSegBoundary,
}

/// A bracket class: a bitset for single-byte chars, ranges for multibyte ones.
#[derive(Clone, Debug)]
pub struct Class {
    pub bs: [u64; 4],
    pub mb: Vec<(u32, u32)>,
    pub not: bool,
}

impl Class {
    pub fn new() -> Class {
        Class { bs: [0; 4], mb: Vec::new(), not: false }
    }

    pub fn set_bit(&mut self, b: u32) {
        self.bs[(b >> 6) as usize] |= 1u64 << (b & 63);
    }

    pub fn clear_bit(&mut self, b: u32) {
        self.bs[(b >> 6) as usize] &= !(1u64 << (b & 63));
    }

    pub fn bit(&self, b: u32) -> bool {
        b < 256 && self.bs[(b >> 6) as usize] & (1u64 << (b & 63)) != 0
    }

    pub fn add_range(&mut self, a: u32, b: u32) {
        self.mb.push((a, b));
    }

    /// Sorts and merges the multibyte ranges.
    pub fn normalize(&mut self) {
        let mut v = std::mem::take(&mut self.mb);
        v.sort();
        let mut out: Vec<(u32, u32)> = Vec::new();
        let mut i = 0;
        while i < v.len() {
            let (s, e) = v[i];
            let n = out.len();
            if n > 0 && (out[n - 1].1 >= s || out[n - 1].1 + 1 == s) {
                if e > out[n - 1].1 {
                    out[n - 1].1 = e;
                }
            } else {
                out.push((s, e));
            }
            i += 1;
        }
        self.mb = out;
    }

    /// Membership ignoring the NOT flag, as Oniguruma's is_code_in_cc sees codes.
    pub fn raw_has(&self, code: u32) -> bool {
        if code >= 0x80 {
            unicode::in_ranges(&self.mb, code)
        } else {
            self.bit(code)
        }
    }

    pub fn add_code(&mut self, code: u32) {
        if code >= 0x80 {
            self.mb.push((code, code));
        } else {
            self.set_bit(code);
        }
    }

    /// Whether a char of byte length `len` and value `code` is in the class.
    pub fn matches(&self, code: u32, len: usize) -> bool {
        let found = if len == 1 { self.bit(code) } else { unicode::in_ranges(&self.mb, code) };
        found != self.not
    }
}

#[derive(Clone, Debug)]
pub struct Quant {
    pub lower: i64,
    pub upper: i64,
    pub greedy: bool,
    pub body: Node,
}

#[derive(Clone, Debug)]
pub struct Backref {
    pub refs: Vec<usize>,
    pub ignorecase: bool,
    pub level: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct IfElse {
    pub cond: Node,
    pub then: Option<Node>,
    pub els: Option<Node>,
}

#[derive(Clone, Debug)]
pub enum Node {
    Empty,
    /// UTF-8 bytes, and whether the string matches case-insensitively.
    Str(Vec<u8>, bool),
    Class(Box<Class>),
    Word(bool),
    Any(bool),
    TrueAny,
    Anchor(Anchor),
    Look(bool, bool, Box<Node>),
    List(Vec<Node>),
    Alt(Vec<Node>),
    Quant(Box<Quant>),
    Capture(usize, Box<Node>),
    Atomic(Box<Node>),
    Backref(Box<Backref>),
    Checker(Box<Backref>),
    IfElse(Box<IfElse>),
    Keep,
    Fail,
}

/// The parse result: the tree plus the capture and name tables.
pub struct Parsed {
    pub root: Node,
    pub num_mem: usize,
    pub names: Vec<(String, Vec<usize>)>,
    pub has_backref: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum T {
    Eot,
    CrudeByte,
    Char,
    Str,
    CodePoint,
    AnyChar,
    CharType,
    Backref,
    Call,
    Anchor,
    Repeat,
    Interval,
    Alt,
    Open,
    Close,
    OpenCC,
    Quote,
    Property,
    Keep,
    GeneralNewline,
    NoNewline,
    TrueAnychar,
    TextSegment,
    CcClose,
    CcRange,
    CcPosix,
}

#[derive(Clone, Debug)]
struct Tok {
    t: T,
    escaped: bool,
    base: u32,
    backp: usize,
    code: u32,
    byte: u8,
    anchor: Anchor,
    lower: i64,
    upper: i64,
    greedy: bool,
    possessive: bool,
    ctype: usize,
    not: bool,
    refs: Vec<usize>,
    level: Option<i64>,
    cp_continue: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Cs {
    Value,
    Range,
    Complete,
    Start,
}

#[derive(Clone, Copy, PartialEq)]
enum Cv {
    Undef,
    Sb,
    Mb,
    Cprop,
}

struct P {
    pat: Vec<u32>,
    p: usize,
    opts: u32,
    num_mem: usize,
    names: Vec<(String, Vec<usize>)>,
    has_backref: bool,
    depth: usize,
}

fn err<X>(m: &str) -> Result<X, String> {
    Err(m.to_string())
}

fn code_len(code: u32) -> Result<usize, String> {
    if code < 0x80 {
        Ok(1)
    } else if code < 0x800 {
        Ok(2)
    } else if code < 0x10000 {
        Ok(3)
    } else if code < 0x200000 {
        Ok(4)
    } else {
        err("invalid code point value")
    }
}

/// Oniguruma's UTF-8 encoder, which also accepts surrogates and codes up to 0x1FFFFF.
pub fn push_utf8(code: u32, out: &mut Vec<u8>) {
    if code < 0x80 {
        out.push(code as u8);
    } else if code < 0x800 {
        out.push(0xC0 | (code >> 6) as u8);
        out.push(0x80 | (code & 0x3F) as u8);
    } else if code < 0x10000 {
        out.push(0xE0 | (code >> 12) as u8);
        out.push(0x80 | ((code >> 6) & 0x3F) as u8);
        out.push(0x80 | (code & 0x3F) as u8);
    } else {
        out.push(0xF0 | ((code >> 18) & 0x07) as u8);
        out.push(0x80 | ((code >> 12) & 0x3F) as u8);
        out.push(0x80 | ((code >> 6) & 0x3F) as u8);
        out.push(0x80 | (code & 0x3F) as u8);
    }
}

/// Byte length of the UTF-8 char starting with `b`, Oniguruma style (stray bytes are 1).
pub fn enc_len(b: u8) -> usize {
    if b < 0xC0 {
        1
    } else if b < 0xE0 {
        2
    } else if b < 0xF0 {
        3
    } else if b < 0xF5 {
        4
    } else {
        1
    }
}

fn is_word_code(c: u32) -> bool {
    if c < 0x80 {
        return (c as u8).is_ascii_alphanumeric() || c == b'_' as u32;
    }
    unicode::in_ranges(&unicode::posix(unicode::CT_WORD), c)
}

fn is_xdigit(c: u32) -> bool {
    c < 0x80 && (c as u8).is_ascii_hexdigit()
}

fn is_digit(c: u32) -> bool {
    (b'0' as u32..=b'9' as u32).contains(&c)
}

fn xval(c: u32) -> u32 {
    let b = c as u8;
    if b.is_ascii_digit() {
        (b - b'0') as u32
    } else if b.is_ascii_lowercase() {
        (b - b'a') as u32 + 10
    } else {
        (b - b'A') as u32 + 10
    }
}

fn is_alpha_ascii(c: u32) -> bool {
    c < 0x80 && (c as u8).is_ascii_alphabetic()
}

fn new_tok() -> Tok {
    Tok {
        t: T::Eot,
        escaped: false,
        base: 0,
        backp: 0,
        code: 0,
        byte: 0,
        anchor: Anchor::BeginBuf,
        lower: 0,
        upper: 0,
        greedy: true,
        possessive: false,
        ctype: 0,
        not: false,
        refs: Vec::new(),
        level: None,
        cp_continue: false,
    }
}

/// Parses `pattern` with Oniguruma's ONIG_SYNTAX_PERL_NT rules.
pub fn parse(pattern: &str, opts: u32) -> Result<Parsed, String> {
    let mut pat = Vec::new();
    for c in pattern.chars() {
        pat.push(c as u32);
    }
    let mut ps = P { pat, p: 0, opts, num_mem: 0, names: Vec::new(), has_backref: false, depth: 0 };
    let mut tok = new_tok();
    ps.fetch_token(&mut tok)?;
    let (root, _) = ps.alts(&mut tok, T::Eot, false)?;
    Ok(Parsed { root, num_mem: ps.num_mem, names: ps.names, has_backref: ps.has_backref })
}

impl P {
    fn end(&self) -> bool {
        self.p >= self.pat.len()
    }

    fn fetch(&mut self) -> u32 {
        let c = self.pat[self.p];
        self.p += 1;
        c
    }

    fn peek(&self) -> u32 {
        self.pat[self.p]
    }

    fn peek_is(&self, c: char) -> bool {
        !self.end() && self.pat[self.p] == c as u32
    }

    fn inc_depth(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > PARSE_DEPTH_LIMIT {
            return err("parse depth limit over");
        }
        Ok(())
    }

    fn text(&self, a: usize, b: usize) -> String {
        let mut s = String::new();
        let mut i = a;
        while i < b && i < self.pat.len() {
            if let Some(c) = char::from_u32(self.pat[i]) {
                s.push(c);
            }
            i += 1;
        }
        s
    }

    fn name_err(&self, msg: &str, a: usize, b: usize) -> String {
        let mut name = self.text(a, b);
        if name.len() > 27 {
            let mut cut = 27;
            while !name.is_char_boundary(cut) {
                cut -= 1;
            }
            name.truncate(cut);
            name.push_str("...");
        }
        msg.replace("%n", &name)
    }

    fn scan_number(&mut self) -> i64 {
        let mut num: i64 = 0;
        while !self.end() {
            let c = self.peek();
            if is_digit(c) {
                let v = (c - b'0' as u32) as i64;
                if (i32::MAX as i64 - v) / 10 < num {
                    return -1;
                }
                num = num * 10 + v;
                self.p += 1;
            } else {
                break;
            }
        }
        num
    }

    fn scan_hex(&mut self, minlen: usize, maxlen: usize) -> Result<u32, String> {
        let mut code: u64 = 0;
        let mut n = 0;
        while !self.end() && n < maxlen {
            let c = self.peek();
            if is_xdigit(c) {
                n += 1;
                code = (code << 4) + xval(c) as u64;
                if code > u32::MAX as u64 {
                    return err("too big number");
                }
                self.p += 1;
            } else {
                break;
            }
        }
        if n < minlen {
            return err("invalid code point value");
        }
        Ok(code as u32)
    }

    fn scan_octal(&mut self, minlen: usize, maxlen: usize) -> Result<u32, String> {
        let mut code: u64 = 0;
        let mut n = 0;
        while !self.end() && n < maxlen {
            let c = self.peek();
            if is_digit(c) && c < b'8' as u32 {
                n += 1;
                code = (code << 3) + (c - b'0' as u32) as u64;
                if code > u32::MAX as u64 {
                    return err("too big number");
                }
                self.p += 1;
            } else {
                break;
            }
        }
        if n < minlen {
            return err("invalid code point value");
        }
        Ok(code as u32)
    }

    fn scan_base(&mut self, base: u32) -> Result<u32, String> {
        if base == 16 {
            self.scan_hex(1, 8)
        } else {
            self.scan_octal(1, 11)
        }
    }

    fn is_base_digit(c: u32, base: u32) -> bool {
        if base == 16 {
            is_xdigit(c)
        } else {
            is_digit(c) && c < b'8' as u32
        }
    }

    // Validates the rest of a multi-code-point \x{...}; returns how many codes follow.
    fn check_cp_seq(&self, base: u32, in_cc: bool, state_range: bool) -> Result<usize, String> {
        let mut q = P {
            pat: Vec::new(),
            p: 0,
            opts: 0,
            num_mem: 0,
            names: Vec::new(),
            has_backref: false,
            depth: 0,
        };
        q.pat = self.pat[self.p..].to_vec();
        let mut end_digit = false;
        let mut n = 0;
        let mut state = if state_range { 0 } else { 1 };
        while !q.end() {
            let mut c = q.fetch();
            if c == b'}' as u32 {
                if in_cc && state == 2 {
                    return err("invalid code point value");
                }
                return Ok(n);
            }
            if c == b' ' as u32 || c == b'\n' as u32 {
                while !q.end() {
                    c = q.fetch();
                    if c != b' ' as u32 && c != b'\n' as u32 {
                        break;
                    }
                }
                if c == b' ' as u32 || c == b'\n' as u32 {
                    return err("invalid code point value");
                }
            } else if in_cc && c == b'-' as u32 {
                if state != 1 || q.end() {
                    return err("invalid code point value");
                }
                end_digit = false;
                state = 2;
                continue;
            } else if end_digit {
                if Self::is_base_digit(c, base) {
                    return err("too long wide-char value");
                }
                return err("invalid code point value");
            }
            if c == b'}' as u32 {
                if in_cc && state == 2 {
                    return err("invalid code point value");
                }
                return Ok(n);
            }
            if in_cc && c == b'-' as u32 {
                if state != 1 || q.end() {
                    return err("invalid code point value");
                }
                end_digit = false;
                state = 2;
                continue;
            }
            q.p -= 1;
            q.scan_base(base)?;
            n += 1;
            end_digit = true;
            state = if state == 2 { 0 } else { 1 };
        }
        err("invalid code point value")
    }

    // Returns 1 at the end of a code point sequence, 2 at a range dash, 0 with a code.
    fn next_code_point(&mut self, base: u32, in_cc: bool) -> Result<(i32, u32), String> {
        while !self.end() {
            let c = self.fetch();
            if c != b' ' as u32 && c != b'\n' as u32 {
                if c == b'}' as u32 {
                    return Ok((1, 0));
                } else if c == b'-' as u32 && in_cc {
                    return Ok((2, 0));
                }
                self.p -= 1;
                break;
            } else if self.end() {
                return err("invalid code point value");
            }
        }
        let code = self.scan_base(base)?;
        Ok((0, code))
    }

    fn conv_backslash(c: u32) -> u32 {
        match char::from_u32(c).unwrap_or('\0') {
            'n' => 10,
            't' => 9,
            'r' => 13,
            'f' => 12,
            'a' => 7,
            'b' => 8,
            'e' => 27,
            _ => c,
        }
    }

    fn escaped_value_raw(&mut self) -> Result<u32, String> {
        if self.end() {
            return err("end pattern at escape");
        }
        let c = self.fetch();
        if c == b'c' as u32 {
            if self.end() {
                return err("end pattern at control");
            }
            let mut c2 = self.fetch();
            if c2 == b'?' as u32 {
                return Ok(0o177);
            }
            if c2 == b'\\' as u32 {
                c2 = self.escaped_value_raw()?;
            }
            return Ok(c2 & 0x9f);
        }
        Ok(Self::conv_backslash(c))
    }

    fn escaped_value(&mut self) -> Result<u32, String> {
        let v = self.escaped_value_raw()?;
        code_len(v)?;
        Ok(v)
    }

    fn rel_to_abs(&self, rel: i64) -> i64 {
        if rel > 0 {
            if rel > i32::MAX as i64 - self.num_mem as i64 {
                return -1;
            }
            self.num_mem as i64 + rel
        } else {
            self.num_mem as i64 + 1 + rel
        }
    }

    fn name_to_groups(&self, name: &str) -> Option<Vec<usize>> {
        let mut i = 0;
        while i < self.names.len() {
            if self.names[i].0 == name {
                return Some(self.names[i].1.clone());
            }
            i += 1;
        }
        None
    }

    // Oniguruma's fetch_name: returns (name_end, number kind, number).
    fn fetch_name(&mut self, start: u32, is_ref: bool) -> Result<(usize, i32, i64), String> {
        let end_code = match start {
            0x3C => 0x3E,
            0x27 => 0x27,
            _ => 0x29,
        };
        let src = self.p;
        let mut name_end = self.pat.len();
        let mut num_type = 0;
        let mut sign: i64 = 1;
        let mut pnum_head = src;
        let mut digit_count = 0;
        let mut r = "";
        if self.end() {
            return err("group name is empty");
        }
        let mut c = self.fetch();
        if c == end_code {
            return err("group name is empty");
        }
        if is_digit(c) {
            if is_ref {
                num_type = 1;
            } else {
                r = "invalid group name <%n>";
            }
            digit_count += 1;
        } else if c == b'-' as u32 || c == b'+' as u32 {
            if is_ref {
                num_type = 2;
                sign = if c == b'-' as u32 { -1 } else { 1 };
                pnum_head = self.p;
            } else {
                r = "invalid group name <%n>";
            }
        } else if !is_word_code(c) {
            r = "invalid char in group name <%n>";
        }
        if r.is_empty() {
            while !self.end() {
                name_end = self.p;
                c = self.fetch();
                if c == end_code || c == b')' as u32 {
                    if num_type != 0 && digit_count == 0 {
                        r = "invalid group name <%n>";
                    }
                    break;
                }
                if num_type != 0 {
                    if is_digit(c) {
                        digit_count += 1;
                    } else {
                        num_type = 0;
                    }
                }
            }
            if c != end_code {
                return Err(self.name_err("invalid group name <%n>", src, name_end));
            }
            let _ = r;
            let mut num = 0;
            if num_type != 0 {
                let save = self.p;
                self.p = pnum_head;
                num = self.scan_number();
                self.p = save;
                if num < 0 {
                    return err("too big number");
                }
                if num == 0 && num_type == 2 {
                    return Err(self.name_err("invalid group name <%n>", src, name_end));
                }
                num *= sign;
            }
            return Ok((name_end, num_type, num));
        }
        while !self.end() {
            name_end = self.p;
            c = self.fetch();
            if c == end_code || c == b')' as u32 {
                break;
            }
        }
        if self.end() {
            name_end = self.pat.len();
        }
        Err(self.name_err(r, src, name_end))
    }

    // fetch_name_with_level for \k<...> and conditions.
    fn fetch_name_level(&mut self, start: u32) -> Result<(usize, i32, i64, Option<i64>), String> {
        let end_code = match start {
            0x3C => 0x3E,
            0x27 => 0x27,
            _ => 0x29,
        };
        let src = self.p;
        let mut num_type = 0;
        let mut sign: i64 = 1;
        let mut pnum_head = src;
        let mut digit_count = 0;
        let mut name_end = self.pat.len();
        let mut r = "";
        let mut level = None;
        if self.end() {
            return err("group name is empty");
        }
        let mut c = self.fetch();
        if c == end_code {
            return err("group name is empty");
        }
        if is_digit(c) {
            num_type = 1;
            digit_count += 1;
        } else if c == b'-' as u32 {
            num_type = 2;
            sign = -1;
            pnum_head = self.p;
        } else if c == b'+' as u32 {
            num_type = 2;
            pnum_head = self.p;
        } else if !is_word_code(c) {
            r = "invalid char in group name <%n>";
        }
        while !self.end() {
            name_end = self.p;
            c = self.fetch();
            if c == end_code || c == b')' as u32 || c == b'+' as u32 || c == b'-' as u32 {
                if num_type != 0 && digit_count == 0 {
                    r = "invalid group name <%n>";
                }
                break;
            }
            if num_type != 0 {
                if is_digit(c) {
                    digit_count += 1;
                } else {
                    r = "invalid group name <%n>";
                    num_type = 0;
                }
            } else if !is_word_code(c) {
                r = "invalid char in group name <%n>";
            }
        }
        if r.is_empty() && c != end_code {
            let mut ok = false;
            if c == b'+' as u32 || c == b'-' as u32 {
                let flag: i64 = if c == b'-' as u32 { -1 } else { 1 };
                if self.end() {
                    return Err(self.name_err("invalid char in group name <%n>", src, name_end));
                }
                let d = self.fetch();
                if is_digit(d) {
                    self.p -= 1;
                    let lv = self.scan_number();
                    if lv < 0 {
                        return err("too big number");
                    }
                    level = Some(lv * flag);
                    if !self.end() {
                        let e = self.fetch();
                        if e == end_code {
                            ok = true;
                        }
                    }
                }
            }
            if !ok {
                return Err(self.name_err("invalid group name <%n>", src, self.pat.len()));
            }
        }
        if !r.is_empty() {
            return Err(self.name_err(r, src, name_end));
        }
        let mut num = 0;
        if num_type != 0 {
            let save = self.p;
            self.p = pnum_head;
            let mut n: i64 = 0;
            while self.p < name_end && is_digit(self.peek()) {
                n = n * 10 + (self.peek() - b'0' as u32) as i64;
                if n > i32::MAX as i64 {
                    self.p = save;
                    return err("too big number");
                }
                self.p += 1;
            }
            self.p = save;
            if n == 0 && num_type == 2 {
                return Err(self.name_err("invalid group name <%n>", src, name_end));
            }
            num = n * sign;
        }
        Ok((name_end, num_type, num, level))
    }

    fn fetch_interval(&mut self, tok: &mut Tok) -> Result<i32, String> {
        let start = self.p;
        if self.end() {
            return Ok(1);
        }
        let low = self.scan_number();
        if low < 0 || low > MAX_REPEAT {
            return err("too big number for repeat range");
        }
        if self.p == start {
            self.p = start;
            return Ok(1);
        }
        if self.end() {
            self.p = start;
            return Ok(1);
        }
        let c = self.fetch();
        let up;
        let mut r = 0;
        if c == b',' as u32 {
            let prev = self.p;
            let u = self.scan_number();
            if u < 0 || u > MAX_REPEAT {
                return err("too big number for repeat range");
            }
            up = if self.p == prev { INF } else { u };
        } else {
            self.p -= 1;
            up = low;
            r = 2;
        }
        if self.end() {
            self.p = start;
            return Ok(1);
        }
        let c = self.fetch();
        if c != b'}' as u32 {
            self.p = start;
            return Ok(1);
        }
        if up != INF && low > up {
            return err("upper is smaller than lower in repeat range");
        }
        tok.possessive = false;
        tok.t = T::Interval;
        tok.lower = low;
        tok.upper = up;
        Ok(r)
    }

    fn greedy_check(&mut self, tok: &mut Tok) {
        if self.peek_is('?') && !tok.possessive {
            self.p += 1;
            tok.greedy = false;
            tok.possessive = false;
        } else {
            tok.greedy = true;
            if self.peek_is('+') && !tok.possessive {
                self.p += 1;
                tok.possessive = true;
            }
        }
    }

    fn is_posix_bracket_start(&self) -> bool {
        let mut n = 0;
        let mut i = self.p;
        while i < self.pat.len() {
            let x = self.pat[i];
            i += 1;
            if x == b':' as u32 {
                if i < self.pat.len() && self.pat[i] == b']' as u32 {
                    return n != 0;
                }
                return false;
            } else if x == b'^' as u32 && n == 0 {
            } else if !is_alpha_ascii(x) && !(x >= 0x80 && unicode::in_ranges(&unicode::posix(unicode::CT_ALPHA), x)) {
                break;
            }
            n += 1;
        }
        false
    }

    fn fetch_token_cc(&mut self, tok: &mut Tok, state: Cs) -> Result<T, String> {
        if tok.cp_continue {
            let (r, code) = self.next_code_point(tok.base, true)?;
            if r == 1 {
                tok.cp_continue = false;
            } else if r == 2 {
                tok.t = T::CcRange;
                return Ok(tok.t);
            } else {
                tok.t = T::CodePoint;
                tok.code = code;
                return Ok(tok.t);
            }
        }
        if self.end() {
            tok.t = T::Eot;
            return Ok(tok.t);
        }
        let mut c = self.fetch();
        tok.t = T::Char;
        tok.base = 0;
        tok.code = c;
        tok.escaped = false;
        if c == b']' as u32 {
            tok.t = T::CcClose;
        } else if c == b'-' as u32 {
            tok.t = T::CcRange;
        } else if c == b'\\' as u32 {
            if self.end() {
                return err("end pattern at escape");
            }
            c = self.fetch();
            tok.escaped = true;
            tok.code = c;
            match char::from_u32(c).unwrap_or('\0') {
                'w' | 'W' | 'd' | 'D' | 's' | 'S' => {
                    tok.t = T::CharType;
                    tok.ctype = match c as u8 {
                        b'w' | b'W' => unicode::CT_WORD,
                        b'd' | b'D' => unicode::CT_DIGIT,
                        _ => unicode::CT_SPACE,
                    };
                    tok.not = (c as u8).is_ascii_uppercase();
                }
                'p' | 'P' => {
                    if !self.end() && self.peek() == b'{' as u32 {
                        self.p += 1;
                        tok.t = T::Property;
                        tok.not = c == b'P' as u32;
                        if self.peek_is('^') {
                            self.p += 1;
                            tok.not = !tok.not;
                        }
                    }
                }
                'o' | 'x' => {
                    if self.end() {
                        return Ok(tok.t);
                    }
                    let prev = self.p;
                    if self.peek() == b'{' as u32 {
                        self.p += 1;
                        let code = if c == b'x' as u32 {
                            self.scan_hex(0, 8)?
                        } else {
                            self.scan_octal(0, 11)?
                        };
                        let base = if c == b'x' as u32 { 16 } else { 8 };
                        if !self.end() && Self::is_base_digit(self.peek(), if base == 16 { 16 } else { 10 }) {
                            return err("too long wide-char value");
                        }
                        tok.base = base;
                        if self.p > prev + 1 {
                            if self.end() {
                                return err("invalid code point value");
                            }
                            if self.peek() == b'}' as u32 {
                                self.p += 1;
                            } else {
                                let n = self.check_cp_seq(base, true, state == Cs::Range)?;
                                if n == 0 {
                                    return err("invalid code point value");
                                }
                                tok.cp_continue = true;
                            }
                            tok.t = T::CodePoint;
                            tok.code = code;
                        } else {
                            self.p = prev;
                        }
                    } else if c == b'x' as u32 {
                        let code = self.scan_hex(0, 2)?;
                        tok.t = T::CrudeByte;
                        tok.base = 16;
                        tok.byte = code as u8;
                    }
                }
                '0'..='7' => {
                    self.p -= 1;
                    let code = self.scan_octal(0, 3)?;
                    if code >= 256 {
                        return err("too big number");
                    }
                    tok.t = T::CrudeByte;
                    tok.base = 8;
                    tok.byte = code as u8;
                }
                _ => {
                    self.p -= 1;
                    let c2 = self.escaped_value()?;
                    if tok.code != c2 {
                        tok.code = c2;
                        tok.t = T::CodePoint;
                    }
                }
            }
        } else if c == b'[' as u32 {
            if self.peek_is(':') {
                tok.backp = self.p;
                self.p += 1;
                if self.is_posix_bracket_start() {
                    tok.t = T::CcPosix;
                } else {
                    self.p -= 1;
                }
            }
        }
        Ok(tok.t)
    }

    fn fetch_token(&mut self, tok: &mut Tok) -> Result<T, String> {
        if tok.cp_continue {
            let (r, code) = self.next_code_point(tok.base, false)?;
            if r == 1 {
                tok.cp_continue = false;
            } else {
                tok.t = T::CodePoint;
                tok.code = code;
                return Ok(tok.t);
            }
        }
        loop {
            if self.end() {
                tok.t = T::Eot;
                return Ok(tok.t);
            }
            tok.t = T::Str;
            tok.base = 0;
            tok.backp = self.p;
            let mut c = self.fetch();
            if c == b'\\' as u32 {
                if self.end() {
                    return err("end pattern at escape");
                }
                tok.backp = self.p;
                c = self.fetch();
                tok.code = c;
                tok.escaped = true;
                self.escape_token(tok, c)?;
                return Ok(tok.t);
            }
            tok.code = c;
            tok.escaped = false;
            match char::from_u32(c).unwrap_or('\0') {
                '.' => tok.t = T::AnyChar,
                '*' | '+' | '?' => {
                    tok.t = T::Repeat;
                    tok.lower = if c == b'+' as u32 { 1 } else { 0 };
                    tok.upper = if c == b'?' as u32 { 1 } else { INF };
                    tok.possessive = false;
                    self.greedy_check(tok);
                }
                '{' => {
                    let r = self.fetch_interval(tok)?;
                    if r != 1 {
                        self.greedy_check(tok);
                    } else {
                        tok.t = T::Str;
                    }
                }
                '|' => tok.t = T::Alt,
                '(' => {
                    if self.peek_is('?') {
                        let prev = self.p;
                        self.p += 1;
                        if !self.end() {
                            let c2 = self.peek();
                            if c2 == b'#' as u32 {
                                self.p += 1;
                                loop {
                                    if self.end() {
                                        return err("end pattern in group");
                                    }
                                    let d = self.fetch();
                                    if d == b'\\' as u32 {
                                        if !self.end() {
                                            self.p += 1;
                                        }
                                    } else if d == b')' as u32 {
                                        break;
                                    }
                                }
                                continue;
                            }
                            if c2 == b'&' as u32 || c2 == b'R' as u32 || is_digit(c2) {
                                tok.t = T::Call;
                                return Ok(tok.t);
                            }
                            if c2 == b'-' as u32 || c2 == b'+' as u32 {
                                if self.p + 1 < self.pat.len() && is_digit(self.pat[self.p + 1]) {
                                    tok.t = T::Call;
                                    return Ok(tok.t);
                                }
                            }
                        }
                        self.p = prev;
                    }
                    tok.t = T::Open;
                }
                ')' => tok.t = T::Close,
                '^' => {
                    tok.t = T::Anchor;
                    tok.anchor = if self.opts & OPT_SINGLELINE != 0 { Anchor::BeginBuf } else { Anchor::BeginLine };
                }
                '$' => {
                    tok.t = T::Anchor;
                    tok.anchor = if self.opts & OPT_SINGLELINE != 0 { Anchor::SemiEndBuf } else { Anchor::EndLine };
                }
                '[' => tok.t = T::OpenCC,
                '#' => {
                    if self.opts & OPT_EXTEND != 0 {
                        while !self.end() {
                            let d = self.fetch();
                            if d == 10 {
                                break;
                            }
                        }
                        continue;
                    }
                }
                ' ' | '\t' | '\n' | '\r' | '\x0c' => {
                    if self.opts & OPT_EXTEND != 0 {
                        continue;
                    }
                }
                _ => {}
            }
            return Ok(tok.t);
        }
    }

    fn escape_token(&mut self, tok: &mut Tok, c: u32) -> Result<(), String> {
        let ch = char::from_u32(c).unwrap_or('\0');
        match ch {
            'w' | 'W' | 's' | 'S' | 'd' | 'D' => {
                tok.t = T::CharType;
                tok.ctype = match ch {
                    'w' | 'W' => unicode::CT_WORD,
                    'd' | 'D' => unicode::CT_DIGIT,
                    _ => unicode::CT_SPACE,
                };
                tok.not = ch.is_ascii_uppercase();
            }
            'b' | 'B' | 'y' | 'Y' | 'A' | 'Z' | 'z' | 'G' => {
                tok.t = T::Anchor;
                tok.anchor = match ch {
                    'b' => Anchor::WordBoundary,
                    'B' => Anchor::NoWordBoundary,
                    'y' => Anchor::SegBoundary,
                    'Y' => Anchor::NoSegBoundary,
                    'A' => Anchor::BeginBuf,
                    'Z' => Anchor::SemiEndBuf,
                    'z' => Anchor::EndBuf,
                    _ => Anchor::BeginPosition,
                };
            }
            'K' => tok.t = T::Keep,
            'R' => tok.t = T::GeneralNewline,
            'N' => tok.t = T::NoNewline,
            'O' => tok.t = T::TrueAnychar,
            'X' => tok.t = T::TextSegment,
            'Q' => tok.t = T::Quote,
            'o' | 'x' => {
                if self.end() {
                    return Ok(());
                }
                let prev = self.p;
                if self.peek() == b'{' as u32 {
                    self.p += 1;
                    let base = if ch == 'x' { 16 } else { 8 };
                    let code = if ch == 'x' { self.scan_hex(0, 8)? } else { self.scan_octal(0, 11)? };
                    if !self.end() && Self::is_base_digit(self.peek(), if base == 16 { 16 } else { 10 }) {
                        return err("too long wide-char value");
                    }
                    tok.base = base;
                    if self.p > prev + 1 {
                        if self.end() {
                            return err("invalid code point value");
                        }
                        if self.peek() == b'}' as u32 {
                            self.p += 1;
                        } else {
                            let n = self.check_cp_seq(base, false, false)?;
                            if n == 0 {
                                return err("invalid code point value");
                            }
                            tok.cp_continue = true;
                        }
                        tok.t = T::CodePoint;
                        tok.code = code;
                    } else {
                        self.p = prev;
                    }
                } else if ch == 'x' {
                    let code = self.scan_hex(0, 2)?;
                    tok.t = T::CrudeByte;
                    tok.base = 16;
                    tok.byte = code as u8;
                }
            }
            '1'..='9' => {
                self.p -= 1;
                let prev = self.p;
                let r = self.scan_number();
                if r >= 0 && r <= MAX_BACKREF && (r <= self.num_mem as i64 || r <= 9) {
                    tok.t = T::Backref;
                    tok.refs = vec![r as usize];
                    tok.level = None;
                    return Ok(());
                }
                if ch == '8' || ch == '9' {
                    self.p = prev + 1;
                    return Ok(());
                }
                self.p = prev;
                self.octal_escape(tok, 3)?;
            }
            '0' => self.octal_escape(tok, 2)?,
            'k' => {
                if !self.end() {
                    let d = self.fetch();
                    if d == b'<' as u32 || d == b'\'' as u32 {
                        let prev = self.p;
                        let (name_end, num_type, num, level) = self.fetch_name_level(d)?;
                        if num_type != 0 {
                            let n = if num_type == 2 { self.rel_to_abs(num) } else { num };
                            if n <= 0 {
                                return err("invalid backref number/name");
                            }
                            tok.refs = vec![n as usize];
                        } else {
                            let name = self.text(prev, name_end);
                            match self.name_to_groups(&name) {
                                Some(g) => tok.refs = g,
                                None => return Err(self.name_err("undefined name <%n> reference", prev, name_end)),
                            }
                        }
                        tok.t = T::Backref;
                        tok.level = level;
                    } else {
                        self.p -= 1;
                    }
                }
            }
            'g' => {
                if !self.end() {
                    let d = self.peek();
                    if d == b'<' as u32 || d == b'\'' as u32 {
                        tok.t = T::Call;
                    }
                }
            }
            'p' | 'P' => {
                if self.peek_is('{') {
                    self.p += 1;
                    tok.t = T::Property;
                    tok.not = ch == 'P';
                    if self.peek_is('^') {
                        self.p += 1;
                        tok.not = !tok.not;
                    }
                }
            }
            _ => {
                self.p -= 1;
                let c2 = self.escaped_value()?;
                if tok.code != c2 {
                    tok.t = T::CodePoint;
                    tok.code = c2;
                } else {
                    self.p = tok.backp + 1;
                }
            }
        }
        Ok(())
    }

    fn octal_escape(&mut self, tok: &mut Tok, maxlen: usize) -> Result<(), String> {
        let code = self.scan_octal(0, maxlen)?;
        if code >= 256 {
            return err("too big number");
        }
        tok.t = T::CrudeByte;
        tok.base = 8;
        tok.byte = code as u8;
        Ok(())
    }

    fn property(&mut self) -> Result<usize, String> {
        let start = self.p;
        while !self.end() {
            let prev = self.p;
            let c = self.fetch();
            if c == b'}' as u32 {
                let name = self.text(start, prev);
                return match unicode::property(&name) {
                    Some(ct) => Ok(ct),
                    None => Err(self.name_err("invalid character property name {%n}", start, prev)),
                };
            } else if c == b'(' as u32 || c == b')' as u32 || c == b'{' as u32 || c == b'|' as u32 {
                break;
            }
        }
        err("end pattern with unmatched parenthesis")
    }

    fn add_ctype(cc: &mut Class, ctype: usize, not: bool) {
        let ranges = unicode::ctype_ranges(ctype);
        if !not {
            let mut i = 0;
            while i < ranges.len() {
                let (s, e) = ranges[i];
                if e < 0x80 {
                    let mut j = s;
                    while j <= e {
                        cc.set_bit(j);
                        j += 1;
                    }
                } else if s < 0x80 {
                    let mut j = s;
                    while j < 0x80 {
                        cc.set_bit(j);
                        j += 1;
                    }
                    cc.add_range(0x80, e);
                } else {
                    cc.add_range(s, e);
                }
                i += 1;
            }
        } else {
            let mut prev = 0u32;
            let mut i = 0;
            while i < ranges.len() {
                let (s, e) = ranges[i];
                let mut j = prev;
                while j < s && j < 0x80 {
                    cc.set_bit(j);
                    j += 1;
                }
                if s > prev && s > 0x80 {
                    cc.add_range(if prev > 0x80 { prev } else { 0x80 }, s - 1);
                }
                prev = e + 1;
                i += 1;
            }
            let mut j = prev;
            while j < 0x80 {
                cc.set_bit(j);
                j += 1;
            }
            cc.add_range(if prev > 0x80 { prev } else { 0x80 }, 0xFFFF_FFFF);
        }
    }

    fn posix_bracket(&mut self, cc: &mut Class) -> Result<(), String> {
        let names = [
            ("alnum", 13),
            ("alpha", 1),
            ("blank", 2),
            ("cntrl", 3),
            ("digit", 4),
            ("graph", 5),
            ("lower", 6),
            ("print", 7),
            ("punct", 8),
            ("space", 9),
            ("upper", 10),
            ("xdigit", 11),
            ("ascii", 14),
            ("word", 12),
        ];
        let mut not = false;
        if self.peek_is('^') {
            self.p += 1;
            not = true;
        }
        let mut i = 0;
        while i < names.len() {
            let (name, ct) = names[i];
            let n = name.len();
            if self.p + n <= self.pat.len() && self.text(self.p, self.p + n) == name {
                if self.p + n + 2 <= self.pat.len() && self.text(self.p + n, self.p + n + 2) == ":]" {
                    Self::add_ctype(cc, ct, not);
                    self.p += n + 2;
                    return Ok(());
                }
                break;
            }
            i += 1;
        }
        err("invalid POSIX bracket type")
    }

    fn cc_char_next(
        cc: &mut Class,
        from: &mut u32,
        to: u32,
        intype: Cv,
        typ: &mut Cv,
        state: &mut Cs,
    ) -> Result<(), String> {
        match *state {
            Cs::Value => {
                if *typ == Cv::Sb {
                    if *from > 0xff {
                        return err("invalid code point value");
                    }
                    cc.set_bit(*from);
                } else if *typ == Cv::Mb {
                    cc.add_range(*from, *from);
                }
            }
            Cs::Range => {
                if intype == *typ {
                    if intype == Cv::Sb {
                        if *from > 0xff || to > 0xff {
                            return err("invalid code point value");
                        }
                        if *from > to {
                            return err("empty range in char class");
                        }
                        let mut j = *from;
                        while j <= to {
                            cc.set_bit(j);
                            j += 1;
                        }
                    } else {
                        if *from > to {
                            return err("empty range in char class");
                        }
                        cc.add_range(*from, to);
                    }
                } else {
                    if *from > to {
                        return err("empty range in char class");
                    }
                    let mut j = *from;
                    let top = if to < 0xff { to } else { 0xff };
                    while j <= top {
                        cc.set_bit(j);
                        j += 1;
                    }
                    cc.add_range(*from, to);
                }
                *state = Cs::Complete;
            }
            Cs::Complete | Cs::Start => *state = Cs::Value,
        }
        *from = to;
        *typ = intype;
        Ok(())
    }

    fn cc_cprop_next(cc: &mut Class, code: u32, typ: &mut Cv, state: &mut Cs) -> Result<(), String> {
        if *state == Cs::Range {
            return err("char-class value at end of range");
        }
        if *state == Cs::Value {
            if *typ == Cv::Sb {
                cc.set_bit(code);
            } else if *typ == Cv::Mb {
                cc.add_range(code, code);
            }
        }
        *state = Cs::Value;
        *typ = Cv::Cprop;
        Ok(())
    }

    fn code_exist_after(&self, c: u32) -> bool {
        let mut i = self.p;
        let mut in_esc = false;
        while i < self.pat.len() {
            if in_esc {
                in_esc = false;
            } else {
                let x = self.pat[i];
                if x == c {
                    return true;
                }
                if x == b'\\' as u32 {
                    in_esc = true;
                }
            }
            i += 1;
        }
        false
    }

    fn parse_cc(&mut self, tok: &mut Tok) -> Result<Class, String> {
        self.inc_depth()?;
        let mut state = Cs::Start;
        let mut r = self.fetch_token_cc(tok, state)?;
        let neg;
        if r == T::Char && tok.code == b'^' as u32 && !tok.escaped {
            neg = true;
            r = self.fetch_token_cc(tok, state)?;
        } else {
            neg = false;
        }
        if r == T::CcClose {
            if !self.code_exist_after(b']' as u32) {
                return err("empty char-class");
            }
            tok.t = T::Char;
            r = T::Char;
        }
        let mut cc = Class::new();
        let mut curr_code: u32 = 0;
        let mut curr_type = Cv::Undef;
        while r != T::CcClose {
            let mut fetched = false;
            let in_code: u32;
            let in_type: Cv;
            match r {
                T::Char => {
                    in_code = tok.code;
                    in_type = if code_len(in_code)? == 1 { Cv::Sb } else { Cv::Mb };
                    Self::cc_char_next(&mut cc, &mut curr_code, in_code, in_type, &mut curr_type, &mut state)?;
                }
                T::CrudeByte => {
                    let mut buf = vec![tok.byte];
                    let base = tok.base;
                    let psave = self.p;
                    let mut i = 1;
                    while i < 4 {
                        let rr = self.fetch_token_cc(tok, Cs::Complete)?;
                        if rr != T::CrudeByte || tok.base != base {
                            fetched = true;
                            break;
                        }
                        buf.push(tok.byte);
                        i += 1;
                    }
                    let len = enc_len(buf[0]);
                    if i < len {
                        return err("too short multibyte code string");
                    } else if i > len {
                        self.p = psave;
                        let mut k = 1;
                        while k < len {
                            self.fetch_token_cc(tok, Cs::Complete)?;
                            k += 1;
                        }
                        fetched = false;
                    }
                    if len == 1 {
                        in_code = buf[0] as u32;
                        in_type = Cv::Sb;
                    } else {
                        let bytes = &buf[0..len];
                        match std::str::from_utf8(bytes) {
                            Ok(s) => in_code = s.chars().next().map(|c| c as u32).unwrap_or(0),
                            Err(_) => {
                                if !valid_mbc(bytes) {
                                    return err("invalid wide-char value");
                                }
                                in_code = decode_raw(bytes);
                            }
                        }
                        in_type = Cv::Mb;
                    }
                    Self::cc_char_next(&mut cc, &mut curr_code, in_code, in_type, &mut curr_type, &mut state)?;
                }
                T::CodePoint => {
                    in_code = tok.code;
                    in_type = if code_len(in_code)? == 1 { Cv::Sb } else { Cv::Mb };
                    Self::cc_char_next(&mut cc, &mut curr_code, in_code, in_type, &mut curr_type, &mut state)?;
                }
                T::CcPosix => {
                    self.posix_bracket(&mut cc)?;
                    Self::cc_cprop_next(&mut cc, curr_code, &mut curr_type, &mut state)?;
                }
                T::CharType => {
                    Self::add_ctype(&mut cc, tok.ctype, tok.not);
                    Self::cc_cprop_next(&mut cc, curr_code, &mut curr_type, &mut state)?;
                }
                T::Property => {
                    let ct = self.property()?;
                    Self::add_ctype(&mut cc, ct, tok.not);
                    Self::cc_cprop_next(&mut cc, curr_code, &mut curr_type, &mut state)?;
                }
                T::CcRange => {
                    if state == Cs::Value {
                        let rr = self.fetch_token_cc(tok, Cs::Range)?;
                        fetched = true;
                        if rr == T::CcClose {
                            Self::cc_val_entry(&mut cc, &mut curr_code, b'-' as u32, &mut curr_type, &mut state)?;
                        } else if curr_type == Cv::Cprop {
                            return err("unmatched range specifier in char-class");
                        } else {
                            state = Cs::Range;
                        }
                    } else if state == Cs::Start {
                        in_code = tok.code;
                        self.fetch_token_cc(tok, Cs::Value)?;
                        fetched = true;
                        Self::cc_val_entry(&mut cc, &mut curr_code, in_code, &mut curr_type, &mut state)?;
                    } else if state == Cs::Range {
                        in_code = tok.code;
                        in_type = if code_len(in_code)? == 1 { Cv::Sb } else { Cv::Mb };
                        Self::cc_char_next(&mut cc, &mut curr_code, in_code, in_type, &mut curr_type, &mut state)?;
                    } else {
                        let rr = self.fetch_token_cc(tok, Cs::Value)?;
                        fetched = true;
                        Self::cc_val_entry(&mut cc, &mut curr_code, b'-' as u32, &mut curr_type, &mut state)?;
                        let _ = rr;
                    }
                }
                T::Eot => return err("premature end of char-class"),
                _ => return err("internal parser error (bug)"),
            }
            if fetched {
                r = tok.t;
            } else {
                r = self.fetch_token_cc(tok, state)?;
            }
        }
        if state == Cs::Value {
            Self::cc_char_next(&mut cc, &mut curr_code, 0, curr_type, &mut curr_type, &mut state)?;
        }
        cc.not = neg;
        cc.normalize();
        self.depth -= 1;
        Ok(cc)
    }

    fn cc_val_entry(cc: &mut Class, curr: &mut u32, code: u32, typ: &mut Cv, state: &mut Cs) -> Result<(), String> {
        let t = if code_len(code)? == 1 { Cv::Sb } else { Cv::Mb };
        Self::cc_char_next(cc, curr, code, t, typ, state)
    }

    fn new_str(&self, a: usize, b: usize) -> Node {
        let mut v = Vec::new();
        let mut i = a;
        while i < b {
            push_utf8(self.pat[i], &mut v);
            i += 1;
        }
        Node::Str(v, self.opts & OPT_IGNORECASE != 0)
    }

    fn alts(&mut self, tok: &mut Tok, term: T, group_head: bool) -> Result<(Node, T), String> {
        self.inc_depth()?;
        let save = self.opts;
        let (node, mut r) = self.branch(tok, term, group_head)?;
        let top;
        if r == term {
            top = node;
        } else if r == T::Alt {
            let mut v = vec![node];
            while r == T::Alt {
                self.fetch_token(tok)?;
                let (n, rr) = self.branch(tok, term, false)?;
                v.push(n);
                r = rr;
            }
            if tok.t != term {
                return self.alts_err(term);
            }
            top = Node::Alt(v);
        } else {
            return self.alts_err(term);
        }
        self.opts = save;
        self.depth -= 1;
        Ok((top, r))
    }

    fn alts_err<X>(&self, term: T) -> Result<X, String> {
        if term == T::Close {
            err("end pattern with unmatched parenthesis")
        } else {
            err("internal parser error (bug)")
        }
    }

    fn branch(&mut self, tok: &mut Tok, term: T, group_head: bool) -> Result<(Node, T), String> {
        self.inc_depth()?;
        let (node, mut r) = self.exp(tok, term, group_head)?;
        let out;
        if r == T::Eot || r == term || r == T::Alt {
            out = node;
        } else {
            let mut v = Vec::new();
            push_list(&mut v, node);
            while r != T::Eot && r != term && r != T::Alt {
                let (n, rr) = self.exp(tok, term, false)?;
                push_list(&mut v, n);
                r = rr;
            }
            out = Node::List(v);
        }
        self.depth -= 1;
        Ok((out, r))
    }

    fn exp(&mut self, tok: &mut Tok, term: T, group_head: bool) -> Result<(Node, T), String> {
        let mut group;
        let node;
        loop {
            group = 0;
            if tok.t == term || tok.t == T::Alt || tok.t == T::Eot {
                return Ok((Node::Empty, tok.t));
            }
            match tok.t {
                T::Open => {
                    let (n, r) = self.bag(tok)?;
                    if r == 1 {
                        group = if group_head { 2 } else { 1 };
                        node = n;
                    } else if r == 2 {
                        self.fetch_token(tok)?;
                        continue;
                    } else {
                        node = n;
                    }
                }
                T::Close => return err("unmatched close parenthesis"),
                T::Str => {
                    let mut n = self.new_str(tok.backp, self.p);
                    loop {
                        let r = self.fetch_token(tok)?;
                        if r != T::Str {
                            break;
                        }
                        if let Node::Str(v, _) = &mut n {
                            let mut i = tok.backp;
                            while i < self.p {
                                push_utf8(self.pat[i], v);
                                i += 1;
                            }
                        }
                    }
                    return self.repeat(tok, n, 0);
                }
                T::CrudeByte => {
                    let mut v = vec![tok.byte];
                    loop {
                        if v.len() == enc_len(v[0]) {
                            self.fetch_token(tok)?;
                            break;
                        }
                        let r = self.fetch_token(tok)?;
                        if r != T::CrudeByte {
                            return err("too short multibyte code string");
                        }
                        v.push(tok.byte);
                    }
                    if !valid_mbc(&v) {
                        return err("invalid wide-char value");
                    }
                    let n = Node::Str(v, self.opts & OPT_IGNORECASE != 0);
                    return self.repeat(tok, n, 0);
                }
                T::CodePoint => {
                    code_len(tok.code)?;
                    let mut v = Vec::new();
                    push_utf8(tok.code, &mut v);
                    node = Node::Str(v, self.opts & OPT_IGNORECASE != 0);
                }
                T::Quote => {
                    let start = self.p;
                    let mut i = start;
                    let mut qend = self.pat.len();
                    let mut next = self.pat.len();
                    while i < self.pat.len() {
                        if self.pat[i] == b'\\' as u32 && i + 1 < self.pat.len() && self.pat[i + 1] == b'E' as u32 {
                            qend = i;
                            next = i + 2;
                            break;
                        }
                        i += 1;
                    }
                    node = self.new_str(start, qend);
                    self.p = next;
                }
                T::CharType => {
                    if tok.ctype == unicode::CT_WORD {
                        node = Node::Word(tok.not);
                    } else {
                        let mut cc = Class::new();
                        Self::add_ctype(&mut cc, tok.ctype, false);
                        cc.normalize();
                        cc.not = tok.not;
                        node = Node::Class(Box::new(cc));
                    }
                }
                T::Property => {
                    let ct = self.property()?;
                    if ct == unicode::CT_WORD {
                        node = Node::Word(tok.not);
                    } else {
                        let mut cc = Class::new();
                        Self::add_ctype(&mut cc, ct, false);
                        cc.normalize();
                        cc.not = tok.not;
                        node = Node::Class(Box::new(cc));
                    }
                }
                T::OpenCC => {
                    let cc = self.parse_cc(tok)?;
                    if self.opts & OPT_IGNORECASE != 0 {
                        node = fold_class(cc);
                    } else {
                        node = Node::Class(Box::new(cc));
                    }
                }
                T::AnyChar => node = Node::Any(self.opts & OPT_MULTILINE != 0),
                T::Backref => {
                    self.has_backref = true;
                    node = Node::Backref(Box::new(Backref {
                        refs: tok.refs.clone(),
                        ignorecase: self.opts & OPT_IGNORECASE != 0,
                        level: tok.level,
                    }));
                }
                T::Call => return err("subexpression calls are not supported"),
                T::Anchor => node = Node::Anchor(tok.anchor),
                T::Repeat | T::Interval => return err("target of repeat operator is not specified"),
                T::Keep => node = Node::Keep,
                T::GeneralNewline => {
                    let mut cc = Class::new();
                    let mut b = 10;
                    while b <= 13 {
                        cc.set_bit(b);
                        b += 1;
                    }
                    cc.add_range(0x85, 0x85);
                    cc.add_range(0x2028, 0x2029);
                    cc.normalize();
                    node = Node::IfElse(Box::new(IfElse {
                        cond: Node::Str(vec![13, 10], false),
                        then: None,
                        els: Some(Node::Class(Box::new(cc))),
                    }));
                }
                T::NoNewline => node = Node::Any(false),
                T::TrueAnychar => node = Node::TrueAny,
                T::TextSegment => {
                    let inner = Node::Quant(Box::new(Quant {
                        lower: 0,
                        upper: INF,
                        greedy: true,
                        body: Node::List(vec![Node::Anchor(Anchor::NoSegBoundary), Node::TrueAny]),
                    }));
                    node = Node::Atomic(Box::new(Node::List(vec![Node::TrueAny, inner])));
                }
                _ => return err("internal parser error (bug)"),
            }
            break;
        }
        self.fetch_token(tok)?;
        self.repeat(tok, node, group)
    }

    fn repeat(&mut self, tok: &mut Tok, first: Node, group0: i32) -> Result<(Node, T), String> {
        let mut parts: Vec<Node> = Vec::new();
        let mut cur = first;
        let mut group = group0;
        let mut depth = 0;
        while tok.t == T::Repeat || tok.t == T::Interval {
            if is_invalid_quant_target(&cur) {
                return err("target of repeat operator is invalid");
            }
            depth += 1;
            if self.depth + depth > PARSE_DEPTH_LIMIT {
                return err("parse depth limit over");
            }
            let mut q = Quant { lower: tok.lower, upper: tok.upper, greedy: tok.greedy, body: Node::Empty };
            let possessive = tok.possessive;
            let mut split_head: Option<Node> = None;
            let target = cur;
            let one = q.lower == 1 && q.upper == 1;
            let qn: Node;
            if one {
                qn = target;
            } else {
                match target {
                    Node::Str(v, ic) if group == 0 && char_count(&v) > 1 => {
                        let cut = last_char_start(&v);
                        split_head = Some(Node::Str(v[..cut].to_vec(), ic));
                        q.body = Node::Str(v[cut..].to_vec(), ic);
                        qn = Node::Quant(Box::new(q));
                    }
                    Node::Quant(inner) => {
                        qn = assign_nested(q, *inner)?;
                    }
                    t => {
                        q.body = t;
                        qn = Node::Quant(Box::new(q));
                    }
                }
            }
            let qn = if possessive && !one { Node::Atomic(Box::new(qn)) } else if possessive { qn } else { qn };
            if let Some(h) = split_head {
                parts.push(h);
            }
            cur = qn;
            group = 0;
            self.fetch_token(tok)?;
        }
        if parts.is_empty() {
            return Ok((cur, tok.t));
        }
        parts.push(cur);
        Ok((Node::List(parts), tok.t))
    }

    fn add_mem(&mut self) -> usize {
        self.num_mem += 1;
        self.num_mem
    }

    fn named_group(&mut self, c: u32, tok: &mut Tok) -> Result<(Node, i32), String> {
        let name_start = self.p;
        let (name_end, _, _) = self.fetch_name(c, false)?;
        let num = self.add_mem();
        let name = self.text(name_start, name_end);
        let mut i = 0;
        let mut found = false;
        while i < self.names.len() {
            if self.names[i].0 == name {
                self.names[i].1.push(num);
                found = true;
                break;
            }
            i += 1;
        }
        if !found {
            self.names.push((name, vec![num]));
        }
        self.fetch_token(tok)?;
        let (body, _) = self.alts(tok, T::Close, false)?;
        Ok((Node::Capture(num, Box::new(body)), 0))
    }

    // Returns 0 for a node, 1 for a plain group, 2 for an isolated option.
    fn bag(&mut self, tok: &mut Tok) -> Result<(Node, i32), String> {
        if self.end() {
            return err("end pattern with unmatched parenthesis");
        }
        let mut option = self.opts;
        let mut c = self.peek();
        if c == b'?' as u32 {
            self.p += 1;
            if self.end() {
                return err("end pattern in group");
            }
            c = self.fetch();
            match char::from_u32(c).unwrap_or('\0') {
                ':' => {
                    self.fetch_token(tok)?;
                    let (n, _) = self.alts(tok, T::Close, false)?;
                    return Ok((n, 1));
                }
                '=' | '!' => {
                    self.fetch_token(tok)?;
                    let (n, _) = self.alts(tok, T::Close, false)?;
                    return Ok((Node::Look(true, c == b'!' as u32, Box::new(n)), 0));
                }
                '>' => {
                    self.fetch_token(tok)?;
                    let (n, _) = self.alts(tok, T::Close, false)?;
                    return Ok((Node::Atomic(Box::new(n)), 0));
                }
                '\'' => return self.named_group(c, tok),
                '<' => {
                    if self.end() {
                        return err("end pattern with unmatched parenthesis");
                    }
                    let d = self.fetch();
                    if d == b'=' as u32 || d == b'!' as u32 {
                        self.fetch_token(tok)?;
                        let (n, _) = self.alts(tok, T::Close, false)?;
                        return Ok((Node::Look(false, d == b'!' as u32, Box::new(n)), 0));
                    }
                    self.p -= 1;
                    return self.named_group(b'<' as u32, tok);
                }
                '~' => return err("absent operator is not supported"),
                '{' => return err("callouts are not supported"),
                '(' => return self.if_else(tok),
                '-' | 'i' | 'm' | 's' | 'x' => {
                    let mut neg = false;
                    loop {
                        match char::from_u32(c).unwrap_or('\0') {
                            ':' | ')' => {}
                            '-' => neg = true,
                            'x' => option = negate(option, OPT_EXTEND, neg),
                            'i' => option = negate(option, OPT_IGNORECASE, neg),
                            's' => option = negate(option, OPT_MULTILINE, neg),
                            'm' => option = negate(option, OPT_SINGLELINE, !neg),
                            _ => return err("undefined group option"),
                        }
                        if c == b')' as u32 {
                            self.opts = option;
                            return Ok((Node::Empty, 2));
                        } else if c == b':' as u32 {
                            let prev = self.opts;
                            self.opts = option;
                            self.fetch_token(tok)?;
                            let r = self.alts(tok, T::Close, false);
                            self.opts = prev;
                            let (n, _) = r?;
                            return Ok((n, 0));
                        }
                        if self.end() {
                            return err("end pattern in group");
                        }
                        c = self.fetch();
                    }
                }
                _ => return err("undefined group option"),
            }
        } else if c == b'*' as u32 {
            return err("callouts are not supported");
        }
        let num = self.add_mem();
        self.fetch_token(tok)?;
        let (body, _) = self.alts(tok, T::Close, false)?;
        Ok((Node::Capture(num, Box::new(body)), 0))
    }

    fn if_else(&mut self, tok: &mut Tok) -> Result<(Node, i32), String> {
        if self.end() {
            return err("end pattern in group");
        }
        let c = self.fetch();
        if self.end() {
            return err("end pattern in group");
        }
        let mut cond: Option<Node> = None;
        let mut is_checker = false;
        if is_digit(c) || c == b'-' as u32 || c == b'+' as u32 || c == b'<' as u32 || c == b'\'' as u32 {
            let enclosed = c == b'<' as u32 || c == b'\'' as u32;
            if !enclosed {
                self.p -= 1;
            }
            let prev = self.p;
            let res = self.fetch_name_level(if enclosed { c } else { b'(' as u32 });
            match res {
                Err(e) => {
                    if enclosed {
                        return Err(e);
                    }
                    self.p = prev;
                }
                Ok((name_end, num_type, num, level)) => {
                    is_checker = true;
                    let refs;
                    if num_type != 0 {
                        let n = if num_type == 2 { self.rel_to_abs(num) } else { num };
                        if n <= 0 {
                            return err("invalid backref number/name");
                        }
                        refs = vec![n as usize];
                    } else {
                        let name = self.text(prev, name_end);
                        match self.name_to_groups(&name) {
                            Some(g) => refs = g,
                            None => return err("undefined name <%n> reference")
                                .map_err(|e: String| self.name_err(&e, prev, name_end)),
                        }
                    }
                    self.has_backref = true;
                    cond = Some(Node::Checker(Box::new(Backref { refs, ignorecase: false, level })));
                    if enclosed {
                        if self.end() {
                            return err("end pattern in group");
                        }
                        let d = self.fetch();
                        if d != b')' as u32 {
                            return err("end pattern in group");
                        }
                    }
                }
            }
        } else if c == b'?' as u32 || c == b'*' as u32 {
            return err("callouts are not supported");
        } else {
            self.p -= 1;
        }
        let cond = match cond {
            Some(n) => n,
            None => {
                self.fetch_token(tok)?;
                let (n, _) = self.alts(tok, T::Close, false)?;
                n
            }
        };
        if self.end() {
            return err("end pattern in group");
        }
        if self.peek_is(')') {
            if !is_checker {
                return err("invalid if-else syntax");
            }
            self.p += 1;
            return Ok((cond, 0));
        }
        let mut then_empty = false;
        if self.peek_is('|') {
            self.p += 1;
            then_empty = true;
        }
        self.fetch_token(tok)?;
        let (target, _) = self.alts(tok, T::Close, true)?;
        let (then, els);
        if then_empty {
            then = None;
            els = Some(target);
        } else {
            match target {
                Node::Alt(mut v) => {
                    let first = v.remove(0);
                    then = Some(first);
                    if v.len() == 1 {
                        els = v.pop();
                    } else {
                        els = Some(Node::Alt(v));
                    }
                }
                t => {
                    then = Some(t);
                    els = None;
                }
            }
        }
        Ok((Node::IfElse(Box::new(IfElse { cond, then, els })), 0))
    }
}

fn negate(opt: u32, flag: u32, neg: bool) -> u32 {
    if neg {
        opt & !flag
    } else {
        opt | flag
    }
}

fn push_list(v: &mut Vec<Node>, n: Node) {
    match n {
        Node::List(items) => {
            for x in items {
                v.push(x);
            }
        }
        x => v.push(x),
    }
}

fn valid_mbc(b: &[u8]) -> bool {
    let mut i = 0;
    while i < b.len() {
        if b[i] & 0xC0 == 0x80 {
            return false;
        }
        let len = enc_len(b[i]);
        i += 1;
        let mut k = 1;
        while k < len {
            if i >= b.len() || b[i] & 0xC0 != 0x80 {
                return false;
            }
            i += 1;
            k += 1;
        }
    }
    true
}

/// Decodes a char the way Oniguruma's mbc_to_code does, without validation.
pub fn decode_raw(b: &[u8]) -> u32 {
    let len = enc_len(b[0]);
    let len = if len > b.len() { b.len() } else { len };
    if len <= 1 {
        return b[0] as u32;
    }
    let mut n = (b[0] as u32) & ((1u32 << (7 - len)) - 1);
    let mut i = 1;
    while i < len {
        n = (n << 6) | (b[i] as u32 & 0x3F);
        i += 1;
    }
    n
}

fn char_count(v: &[u8]) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < v.len() {
        i += enc_len(v[i]);
        n += 1;
    }
    n
}

fn last_char_start(v: &[u8]) -> usize {
    let mut i = 0;
    let mut last = 0;
    while i < v.len() {
        last = i;
        i += enc_len(v[i]);
    }
    last
}

fn is_invalid_quant_target(n: &Node) -> bool {
    match n {
        Node::Anchor(_) | Node::Look(..) | Node::Keep | Node::Fail => true,
        Node::List(v) => {
            let mut i = 0;
            while i < v.len() {
                if !is_invalid_quant_target(&v[i]) {
                    return false;
                }
                i += 1;
            }
            false
        }
        Node::Alt(v) => {
            let mut i = 0;
            while i < v.len() {
                if is_invalid_quant_target(&v[i]) {
                    return true;
                }
                i += 1;
            }
            false
        }
        _ => false,
    }
}

// ?:0 *:1 +:2 ??:3 *?:4 +?:5
fn qtype(q: &Quant) -> i32 {
    if q.greedy {
        if q.lower == 0 {
            if q.upper == 1 {
                return 0;
            } else if q.upper == INF {
                return 1;
            }
        } else if q.lower == 1 && q.upper == INF {
            return 2;
        }
    } else if q.lower == 0 {
        if q.upper == 1 {
            return 3;
        } else if q.upper == INF {
            return 4;
        }
    } else if q.lower == 1 && q.upper == INF {
        return 5;
    }
    -1
}

// Oniguruma's assign_quantifier_body for a quantifier applied to a quantifier.
fn assign_nested(mut p: Quant, c: Quant) -> Result<Node, String> {
    let pn = qtype(&p);
    let cn = qtype(&c);
    if cn >= 0 && pn < 0 {
        if (cn == 1 || cn == 2) && p.upper != INF && p.upper > 1 && p.greedy {
            p.upper = if p.lower == 0 { 1 } else { p.lower };
        }
        p.body = Node::Quant(Box::new(c));
        return Ok(Node::Quant(Box::new(p)));
    }
    if pn < 0 || cn < 0 {
        if p.lower == p.upper && c.lower == c.upper {
            let n = p.lower * c.lower;
            if n > i32::MAX as i64 {
                return err("too big number for repeat range");
            }
            p.lower = n;
            p.upper = n;
            p.body = c.body;
            return Ok(Node::Quant(Box::new(p)));
        }
        p.body = Node::Quant(Box::new(c));
        return Ok(Node::Quant(Box::new(p)));
    }
    let table: [[u8; 6]; 6] = [
        [1, 2, 2, 5, 4, 0],
        [1, 1, 1, 6, 6, 1],
        [2, 2, 1, 0, 6, 1],
        [1, 4, 4, 1, 4, 4],
        [1, 1, 1, 1, 1, 1],
        [0, 2, 3, 4, 4, 1],
    ];
    match table[cn as usize][pn as usize] {
        1 => Ok(Node::Quant(Box::new(c))),
        2 => {
            p.body = c.body;
            p.lower = 0;
            p.upper = INF;
            p.greedy = true;
            Ok(Node::Quant(Box::new(p)))
        }
        3 => {
            p.body = c.body;
            p.lower = 1;
            p.upper = INF;
            p.greedy = true;
            Ok(Node::Quant(Box::new(p)))
        }
        4 => {
            p.body = c.body;
            p.lower = 0;
            p.upper = INF;
            p.greedy = false;
            Ok(Node::Quant(Box::new(p)))
        }
        5 => {
            p.body = c.body;
            p.lower = 0;
            p.upper = 1;
            p.greedy = false;
            Ok(Node::Quant(Box::new(p)))
        }
        6 => {
            let mut c2 = c;
            c2.lower = 1;
            c2.upper = INF;
            c2.greedy = true;
            p.lower = 0;
            p.upper = 1;
            p.greedy = false;
            p.body = Node::Quant(Box::new(c2));
            Ok(Node::Quant(Box::new(p)))
        }
        _ => {
            p.body = Node::Quant(Box::new(c));
            Ok(Node::Quant(Box::new(p)))
        }
    }
}

// Case-folds a bracket class under (?i), as Oniguruma's i_apply_case_fold does.
fn fold_class(mut cc: Class) -> Node {
    let mut alts: Vec<Node> = Vec::new();
    let n1 = unicode::unfold_count(1);
    let mut g = 0;
    while g < n1 {
        let (key, codes) = unicode::unfold_group(1, g);
        let mut members = vec![key[0]];
        let mut i = 0;
        while i < codes.len() {
            members.push(codes[i]);
            i += 1;
        }
        let mut any = false;
        i = 0;
        while i < members.len() {
            if cc.raw_has(members[i]) {
                any = true;
                break;
            }
            i += 1;
        }
        if any {
            i = 0;
            while i < members.len() {
                if !cc.raw_has(members[i]) {
                    cc.add_code(members[i]);
                    cc.normalize();
                }
                i += 1;
            }
        }
        g += 1;
    }
    let mut n = 2;
    while n <= 3 {
        let count = unicode::unfold_count(n);
        let mut g = 0;
        while g < count {
            let (key, codes) = unicode::unfold_group(n, g);
            let mut j = 0;
            while j < codes.len() {
                let u = codes[j];
                if !cc.not && cc.raw_has(u) {
                    alts.push(fold_string_alt(&key));
                }
                let mut k = 0;
                while k < j {
                    let u2 = codes[k];
                    if cc.raw_has(u) != cc.not && !cc.raw_has(u2) && !cc.not {
                        cc.add_code(u2);
                        cc.normalize();
                    }
                    if cc.raw_has(u2) != cc.not && !cc.raw_has(u) && !cc.not {
                        cc.add_code(u);
                        cc.normalize();
                    }
                    if cc.not && !cc.raw_has(u) && cc.raw_has(u2) {
                        cc.add_code(u);
                        cc.normalize();
                    }
                    if cc.not && !cc.raw_has(u2) && cc.raw_has(u) {
                        cc.add_code(u2);
                        cc.normalize();
                    }
                    k += 1;
                }
                j += 1;
            }
            g += 1;
        }
        n += 1;
    }
    let cnode = Node::Class(Box::new(cc));
    if alts.is_empty() {
        return cnode;
    }
    let mut v = vec![cnode];
    for a in alts {
        v.push(a);
    }
    Node::Alt(v)
}

fn fold_string_alt(key: &[u32]) -> Node {
    let mut parts: Vec<Node> = Vec::new();
    let mut i = 0;
    while i < key.len() {
        let u = unicode::unfolds(&[key[i]]);
        if !u.is_empty() {
            let mut cc = Class::new();
            let mut j = 0;
            while j < u.len() {
                cc.add_code(u[j]);
                j += 1;
            }
            cc.add_code(key[i]);
            cc.normalize();
            parts.push(Node::Class(Box::new(cc)));
        } else {
            let mut bytes = Vec::new();
            push_utf8(key[i], &mut bytes);
            let n = parts.len();
            let mut merged = false;
            if n > 0 {
                if let Node::Str(v, _) = &mut parts[n - 1] {
                    v.extend_from_slice(&bytes);
                    merged = true;
                }
            }
            if !merged {
                parts.push(Node::Str(bytes, false));
            }
        }
        i += 1;
    }
    if parts.len() == 1 {
        parts.pop().unwrap_or(Node::Empty)
    } else {
        Node::List(parts)
    }
}
