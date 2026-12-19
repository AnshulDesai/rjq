//! TOML for `--from toml` and `--to toml`, as jaq 3.2's toml-span reader (TOML 1.0 and the 1.1
//! additions it takes) and writer; dates and times, which jaq lacks, read as strings.
use crate::value::{Map, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

/// The deepest nesting of arrays, inline tables, dotted keys and headers, as in toml-span.
const MAX_DEPTH: usize = 128;

/// Every value in `text`: TOML always gives exactly one table.
pub fn parse(text: &str) -> Result<Vec<Value>, String> {
    Ok(vec![parse_doc(text)?])
}

/// Appends `v` as a TOML document to `out`; nothing is appended on error.
pub fn write(v: &Value, out: &mut String) -> Result<(), String> {
    check(v)?;
    match v {
        Value::Obj(m) => {
            let mut path: Vec<&str> = Vec::new();
            write_table(&mut path, m, out);
            Ok(())
        }
        _ => Err(format!("TOML root must be an object, found: {}", crate::json::to_json(v))),
    }
}

// ---------- tokens ----------

#[derive(Clone, Copy)]
struct Lexer<'a> {
    s: &'a str,
    b: &'a [u8],
    pos: usize,
}

enum Tok<'a> {
    Ws,
    Newline,
    Comment,
    Equals,
    Period,
    Comma,
    Colon,
    Plus,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Keylike(&'a str),
    Str(Cow<'a, str>, bool),
}

fn describe(t: &Tok) -> &'static str {
    match t {
        Tok::Keylike(_) => "an identifier",
        Tok::Equals => "an equals",
        Tok::Period => "a period",
        Tok::Comment => "a comment",
        Tok::Newline => "a newline",
        Tok::Ws => "whitespace",
        Tok::Comma => "a comma",
        Tok::RBrace => "a right brace",
        Tok::LBrace => "a left brace",
        Tok::RBracket => "a right bracket",
        Tok::LBracket => "a left bracket",
        Tok::Str(_, true) => "a multiline string",
        Tok::Str(_, false) => "a string",
        Tok::Colon => "a colon",
        Tok::Plus => "a plus",
    }
}

/// A character as toml-span shows it in messages: whitespace escaped, the rest as is.
fn shown(c: char) -> String {
    if c.is_whitespace() {
        c.escape_default().collect()
    } else {
        c.to_string()
    }
}

fn wanted(expected: &str, found: &str) -> String {
    format!("expected {}, found {}", expected, found)
}

const INVALID_NUMBER: &str = "invalid number";

fn is_keylike(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-' || c == b'_'
}

impl<'a> Lexer<'a> {
    fn new(s: &'a str) -> Lexer<'a> {
        let mut l = Lexer { s, b: s.as_bytes(), pos: 0 };
        if s.starts_with('\u{feff}') {
            l.pos = 3;
        }
        l
    }

    fn byte(&self) -> Option<u8> {
        self.b.get(self.pos).copied()
    }

    /// The next character with CRLF folded to `\n`, without moving.
    fn peek_char(&self) -> Option<char> {
        let c = self.s[self.pos..].chars().next()?;
        if c == '\r' && self.b.get(self.pos + 1) == Some(&b'\n') {
            return Some('\n');
        }
        Some(c)
    }

    /// Takes one character, folding CRLF to `\n`.
    fn one(&mut self) -> Option<char> {
        let c = self.s[self.pos..].chars().next()?;
        if c == '\r' && self.b.get(self.pos + 1) == Some(&b'\n') {
            self.pos += 2;
            return Some('\n');
        }
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eatc(&mut self, c: u8) -> bool {
        if self.byte() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_whitespace(&mut self) {
        while let Some(b' ' | b'\t') = self.byte() {
            self.pos += 1;
        }
    }

    fn at_newline(&self) -> usize {
        match self.byte() {
            Some(b'\n') => 1,
            Some(b'\r') if self.b.get(self.pos + 1) == Some(&b'\n') => 2,
            _ => 0,
        }
    }

    fn eat_newline(&mut self) -> bool {
        let n = self.at_newline();
        self.pos += n;
        n > 0
    }

    // Tab and anything from space up, as toml-span takes; DEL ends the comment, as TOML requires.
    fn comment_body(&mut self) {
        while let Some(c) = self.s[self.pos..].chars().next() {
            if c != '\t' && (c < ' ' || c == '\u{7f}') {
                break;
            }
            self.pos += c.len_utf8();
        }
    }

    fn eat_comment(&mut self) -> Result<bool, String> {
        if !self.eatc(b'#') {
            return Ok(false);
        }
        self.comment_body();
        self.eat_newline_or_eof()?;
        Ok(true)
    }

    fn eat_newline_or_eof(&mut self) -> Result<(), String> {
        match self.step()? {
            None | Some(Tok::Newline) => Ok(()),
            Some(t) => Err(wanted("newline", describe(&t))),
        }
    }

    fn skip_to_newline(&mut self) {
        while let Some(c) = self.one() {
            if c == '\n' {
                break;
            }
        }
    }

    fn step(&mut self) -> Result<Option<Tok<'a>>, String> {
        let start = self.pos;
        let c = match self.one() {
            Some(c) => c,
            None => return Ok(None),
        };
        let t = match c {
            '\n' => Tok::Newline,
            ' ' | '\t' => {
                self.eat_whitespace();
                Tok::Ws
            }
            '#' => {
                self.comment_body();
                Tok::Comment
            }
            '=' => Tok::Equals,
            '.' => Tok::Period,
            ',' => Tok::Comma,
            ':' => Tok::Colon,
            '+' => Tok::Plus,
            '{' => Tok::LBrace,
            '}' => Tok::RBrace,
            '[' => Tok::LBracket,
            ']' => Tok::RBracket,
            '\'' => return self.string(b'\'').map(Some),
            '"' => return self.string(b'"').map(Some),
            c if c.is_ascii() && is_keylike(c as u8) => {
                while let Some(b) = self.byte() {
                    if !is_keylike(b) {
                        break;
                    }
                    self.pos += 1;
                }
                Tok::Keylike(&self.s[start..self.pos])
            }
            c => return Err(format!("unexpected character found: `{}`", shown(c))),
        };
        Ok(Some(t))
    }

    /// A string after its first quote; `"` strings take escapes.
    fn string(&mut self, delim: u8) -> Result<Tok<'a>, String> {
        let basic = delim == b'"';
        let mut multi = false;
        if self.eatc(delim) {
            if self.eatc(delim) {
                multi = true;
            } else {
                return Ok(Tok::Str(Cow::Borrowed(""), false));
            }
        }
        if multi {
            // A newline right after the opening quotes is dropped.
            self.eat_newline();
        }
        let mut owned: Option<String> = None;
        let mut start = self.pos;
        loop {
            // Plain runs need no decoding.
            while let Some(b) = self.byte() {
                if b >= 0x80 || (b >= 0x20 && b != 0x7f && b != delim && b != b'\\') || b == b'\t' {
                    self.pos += 1;
                } else if b == b'\\' && !basic {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let here = self.pos;
            let c = match self.one() {
                Some(c) => c,
                None => return Err("unterminated string".to_string()),
            };
            match c {
                '\n' => {
                    if !multi {
                        return Err("invalid character in string: `\\n`".to_string());
                    }
                    if self.b[here] == b'\r' {
                        let o = owned.get_or_insert_with(String::new);
                        o.push_str(&self.s[start..here]);
                        o.push('\n');
                        start = self.pos;
                    }
                }
                c if c as u32 == delim as u32 => {
                    let mut end = here;
                    if multi {
                        if !self.eatc(delim) {
                            continue;
                        }
                        if !self.eatc(delim) {
                            continue;
                        }
                        if self.eatc(delim) {
                            end += 1;
                        }
                        if self.eatc(delim) {
                            end += 1;
                        }
                    }
                    let val = match owned {
                        Some(mut o) => {
                            o.push_str(&self.s[start..end]);
                            Cow::Owned(o)
                        }
                        None => Cow::Borrowed(&self.s[start..end]),
                    };
                    return Ok(Tok::Str(val, multi));
                }
                '\\' => {
                    let o = owned.get_or_insert_with(String::new);
                    o.push_str(&self.s[start..here]);
                    self.escape(multi, o)?;
                    start = self.pos;
                }
                c => return Err(format!("invalid character in string: `{}`", shown(c))),
            }
        }
    }

    fn escape(&mut self, multi: bool, o: &mut String) -> Result<(), String> {
        let c = match self.one() {
            Some(c) => c,
            None => return Err("unterminated string".to_string()),
        };
        match c {
            '"' => o.push('"'),
            '\\' => o.push('\\'),
            'b' => o.push('\u{8}'),
            'f' => o.push('\u{c}'),
            'n' => o.push('\n'),
            'r' => o.push('\r'),
            't' => o.push('\t'),
            'e' => o.push('\u{1b}'),
            'u' => o.push(self.hex(4)?),
            'U' => o.push(self.hex(8)?),
            'x' => o.push(self.hex(2)?),
            ' ' | '\t' | '\n' if multi => {
                if c != '\n' {
                    loop {
                        match self.peek_char() {
                            Some(' ' | '\t') => {
                                self.one();
                            }
                            Some('\n') => {
                                self.one();
                                break;
                            }
                            Some(_) => {
                                return Err(format!("invalid escape character in string: `{}`", shown(c)))
                            }
                            None => break,
                        }
                    }
                }
                while let Some(' ' | '\t' | '\n') = self.peek_char() {
                    self.one();
                }
            }
            c => return Err(format!("invalid escape character in string: `{}`", shown(c))),
        }
        Ok(())
    }

    fn hex(&mut self, n: usize) -> Result<char, String> {
        let mut v: u32 = 0;
        for _ in 0..n {
            match self.one() {
                Some(c) if c.is_ascii_hexdigit() => v = v * 16 + c.to_digit(16).unwrap_or(0),
                Some(c) => return Err(format!("invalid hex escape character in string: `{}`", shown(c))),
                None => return Err("unterminated string".to_string()),
            }
        }
        char::from_u32(v).ok_or_else(|| format!("invalid escape value: `{}`", v))
    }

    fn table_key(&mut self) -> Result<Key<'a>, String> {
        let pos = self.pos;
        match self.step()? {
            Some(Tok::Keylike(k)) => Ok(Key { name: Cow::Borrowed(k), pos }),
            Some(Tok::Str(_, true)) => Err("multiline strings are not allowed for key".to_string()),
            Some(Tok::Str(v, false)) => Ok(Key { name: v, pos }),
            Some(t) => Err(wanted("a table key", describe(&t))),
            None => Err(wanted("a table key", "eof")),
        }
    }

    /// Expects one punctuation token `want`, named `name` in the message.
    fn expect(&mut self, want: u8, name: &str) -> Result<(), String> {
        if self.eatc(want) {
            return Ok(());
        }
        match self.step()? {
            Some(t) => Err(wanted(name, describe(&t))),
            None => Err(wanted(name, "eof")),
        }
    }
}

// ---------- first pass: lines into raw tables ----------

struct Key<'a> {
    name: Cow<'a, str>,
    pos: usize,
}

enum E<'a> {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Cow<'a, str>),
    Date(&'a str),
    Arr(Vec<E<'a>>),
    Inline(Vec<(Key<'a>, E<'a>)>),
    Dotted(Vec<(Key<'a>, E<'a>)>),
}

struct Raw<'a> {
    header: Vec<Key<'a>>,
    values: Option<Vec<(Key<'a>, E<'a>)>>,
    array: bool,
}

struct Parser<'a> {
    t: Lexer<'a>,
    depth: usize,
}

const DEPTH_MSG: &str = "input exceeds the maximum allowed nesting depth";

impl<'a> Parser<'a> {
    fn tables(&mut self) -> Result<Vec<Raw<'a>>, String> {
        let mut tables = Vec::new();
        let mut cur = Raw { header: Vec::new(), values: None, array: false };
        loop {
            loop {
                self.t.eat_whitespace();
                if self.t.eat_comment()? {
                    continue;
                }
                if self.t.eat_newline() {
                    continue;
                }
                break;
            }
            match self.t.byte() {
                None => break,
                Some(b'[') => {
                    if !cur.header.is_empty() || cur.values.is_some() {
                        tables.push(cur);
                    }
                    self.t.pos += 1;
                    let array = self.t.eatc(b'[');
                    cur = Raw { header: self.header(array)?, values: Some(Vec::new()), array };
                }
                Some(_) => {
                    let key = self.dotted_key()?;
                    self.t.eat_whitespace();
                    self.t.expect(b'=', "an equals")?;
                    self.t.eat_whitespace();
                    let value = self.value_at_depth(1 + key.1.len())?;
                    self.t.eat_whitespace();
                    if !self.t.eat_comment()? {
                        self.t.eat_newline_or_eof()?;
                    }
                    let vals = cur.values.get_or_insert_with(Vec::new);
                    add_dotted(key, value, vals)?;
                }
            }
        }
        if !cur.header.is_empty() || cur.values.is_some() {
            tables.push(cur);
        }
        Ok(tables)
    }

    /// A table header after its brackets; the main lexer then skips to the next line.
    fn header(&mut self, array: bool) -> Result<Vec<Key<'a>>, String> {
        let mut h = self.t;
        self.t.skip_to_newline();
        let mut keys = Vec::new();
        let mut first = true;
        loop {
            h.eat_whitespace();
            if first || h.eatc(b'.') {
                first = false;
                h.eat_whitespace();
                let k = h.table_key()?;
                if keys.len() >= MAX_DEPTH {
                    return Err(DEPTH_MSG.to_string());
                }
                keys.push(k);
            } else {
                h.expect(b']', "a right bracket")?;
                if array {
                    h.expect(b']', "a right bracket")?;
                }
                h.eat_whitespace();
                if !h.eat_comment()? {
                    h.eat_newline_or_eof()?;
                }
                return Ok(keys);
            }
        }
    }

    /// A key and the parts after its dots.
    fn dotted_key(&mut self) -> Result<(Key<'a>, Vec<Key<'a>>), String> {
        let first = self.t.table_key()?;
        let mut rest = Vec::new();
        self.t.eat_whitespace();
        while self.t.eatc(b'.') {
            self.t.eat_whitespace();
            if rest.len() + 1 >= MAX_DEPTH {
                return Err(DEPTH_MSG.to_string());
            }
            rest.push(self.t.table_key()?);
            self.t.eat_whitespace();
        }
        Ok((first, rest))
    }

    fn value_at_depth(&mut self, n: usize) -> Result<E<'a>, String> {
        self.depth += n;
        let v = self.value();
        self.depth -= n;
        v
    }

    fn value(&mut self) -> Result<E<'a>, String> {
        if self.depth > MAX_DEPTH {
            return Err(DEPTH_MSG.to_string());
        }
        let at = self.t.pos;
        match self.t.byte() {
            Some(b'0'..=b'9') => {
                if let Some(n) = datetime(self.t.b, at) {
                    self.t.pos = at + n;
                    return Ok(E::Date(&self.t.s[at..at + n]));
                }
            }
            _ => {}
        }
        match self.t.step()? {
            Some(Tok::Str(v, _)) => Ok(E::Str(v)),
            Some(Tok::Keylike("true")) => Ok(E::Bool(true)),
            Some(Tok::Keylike("false")) => Ok(E::Bool(false)),
            Some(Tok::Keylike(k)) => {
                if k == "inf" || k == "nan" {
                    return self.number(k);
                }
                match k.as_bytes()[0] {
                    b'-' | b'0'..=b'9' => self.number(k),
                    _ => Err("invalid TOML value, did you mean to use a quoted string?".to_string()),
                }
            }
            Some(Tok::Plus) => match self.t.step()? {
                Some(Tok::Keylike(k)) => {
                    // A leading plus is only for decimal numbers, so `+0x1` is an error (jaq takes it).
                    if k.starts_with("0x") || k.starts_with("0o") || k.starts_with("0b") {
                        return Err(INVALID_NUMBER.to_string());
                    }
                    self.number(k)
                }
                _ => Err(INVALID_NUMBER.to_string()),
            },
            Some(Tok::LBrace) => {
                self.depth += 1;
                let r = self.inline_table();
                self.depth -= 1;
                r.map(E::Inline)
            }
            Some(Tok::LBracket) => {
                self.depth += 1;
                let r = self.array();
                self.depth -= 1;
                r.map(E::Arr)
            }
            Some(t) => Err(wanted("a value", describe(&t))),
            None => Err("unexpected eof encountered".to_string()),
        }
    }

    fn number(&mut self, s: &'a str) -> Result<E<'a>, String> {
        if let Some(r) = s.strip_prefix("0x") {
            return integer(r, 16).map(E::Int);
        }
        if let Some(r) = s.strip_prefix("0o") {
            return integer(r, 8).map(E::Int);
        }
        if let Some(r) = s.strip_prefix("0b") {
            return integer(r, 2).map(E::Int);
        }
        if s.contains('e') || s.contains('E') {
            return self.float(s, None).map(E::Float);
        }
        if self.t.eatc(b'.') {
            return match self.t.step()? {
                Some(Tok::Keylike(after)) => self.float(s, Some(after)).map(E::Float),
                _ => Err(INVALID_NUMBER.to_string()),
            };
        }
        match s {
            "inf" => Ok(E::Float(f64::INFINITY)),
            "-inf" => Ok(E::Float(f64::NEG_INFINITY)),
            "nan" => Ok(E::Float(f64::NAN)),
            "-nan" => Ok(E::Float(-f64::NAN)),
            _ => integer(s, 10).map(E::Int),
        }
    }

    fn float(&mut self, s: &'a str, after: Option<&'a str>) -> Result<f64, String> {
        let bad = || INVALID_NUMBER.to_string();
        let (integral, mut suffix) = split_integer(s, true, false, 10)?;
        let mut fraction = None;
        if let Some(after) = after {
            if !suffix.is_empty() {
                return Err(bad());
            }
            let (a, b) = split_integer(after, false, true, 10)?;
            fraction = Some(a);
            suffix = b;
        }
        let mut exponent = None;
        if suffix.starts_with('e') || suffix.starts_with('E') {
            let (a, b) = if suffix.len() == 1 {
                self.t.eatc(b'+');
                match self.t.step()? {
                    Some(Tok::Keylike(e)) => split_integer(e, false, true, 10)?,
                    _ => return Err(bad()),
                }
            } else {
                split_integer(&suffix[1..], true, true, 10)?
            };
            if !b.is_empty() {
                return Err(bad());
            }
            exponent = Some(a);
        } else if !suffix.is_empty() {
            return Err(bad());
        }
        // The number is one run of the input; parse it in place unless it has underscores.
        let start = s.as_ptr() as usize - self.t.s.as_ptr() as usize;
        let text = &self.t.s[start..self.t.pos];
        if !text.contains('_') {
            return match text.parse::<f64>() {
                Ok(n) if n.is_finite() => Ok(n),
                _ => Err(bad()),
            };
        }
        let mut num: String = integral.trim_start_matches('+').chars().filter(|c| *c != '_').collect();
        if let Some(f) = fraction {
            num.push('.');
            num.extend(f.chars().filter(|c| *c != '_'));
        }
        if let Some(e) = exponent {
            num.push('E');
            num.extend(e.chars().filter(|c| *c != '_'));
        }
        match num.parse::<f64>() {
            Ok(n) if n.is_finite() => Ok(n),
            _ => Err(bad()),
        }
    }

    // Whitespace, newlines and comments inside arrays and inline tables.
    fn gap(&mut self) -> Result<(), String> {
        loop {
            self.t.eat_whitespace();
            if !self.t.eat_newline() && !self.t.eat_comment()? {
                return Ok(());
            }
        }
    }

    fn inline_table(&mut self) -> Result<Vec<(Key<'a>, E<'a>)>, String> {
        let mut ret = Vec::new();
        self.gap()?;
        if self.t.eatc(b'}') {
            return Ok(ret);
        }
        loop {
            let key = self.dotted_key()?;
            self.gap()?;
            self.t.expect(b'=', "an equals")?;
            self.gap()?;
            let value = self.value_at_depth(1 + key.1.len())?;
            add_dotted(key, value, &mut ret)?;
            self.gap()?;
            if self.t.eatc(b'}') {
                return Ok(ret);
            }
            self.t.expect(b',', "a comma")?;
            self.gap()?;
            if self.t.eatc(b'}') {
                return Ok(ret);
            }
        }
    }

    fn array(&mut self) -> Result<Vec<E<'a>>, String> {
        let mut ret = Vec::new();
        loop {
            self.gap()?;
            if self.t.eatc(b']') {
                return Ok(ret);
            }
            ret.push(self.value()?);
            self.gap()?;
            if !self.t.eatc(b',') {
                break;
            }
        }
        self.gap()?;
        self.t.expect(b']', "a right bracket")?;
        Ok(ret)
    }
}

/// Splits `s` into a TOML integer and what follows it, as toml-span's `parse_integer` does.
fn split_integer(s: &str, sign: bool, leading_zeros: bool, radix: u32) -> Result<(&str, &str), String> {
    let mut first = true;
    let mut first_zero = false;
    let mut underscore = false;
    let mut end = s.len();
    for (i, c) in s.char_indices() {
        if i == 0 && (c == '+' || c == '-') && sign {
            continue;
        }
        if c == '0' && first {
            first_zero = true;
        } else if c.is_digit(radix) {
            if !first && first_zero && !leading_zeros {
                return Err(INVALID_NUMBER.to_string());
            }
            underscore = false;
        } else if c == '_' && first {
            return Err(INVALID_NUMBER.to_string());
        } else if c == '_' && !underscore {
            underscore = true;
        } else {
            end = i;
            break;
        }
        first = false;
    }
    if first || underscore {
        return Err(INVALID_NUMBER.to_string());
    }
    Ok((&s[..end], &s[end..]))
}

fn integer(s: &str, radix: u32) -> Result<i64, String> {
    let (digits, rest) = split_integer(s, radix == 10, radix != 10, radix)?;
    if !rest.is_empty() {
        return Err(INVALID_NUMBER.to_string());
    }
    let bad = |_| INVALID_NUMBER.to_string();
    let digits = digits.strip_prefix('+').unwrap_or(digits);
    if !digits.contains('_') {
        return i64::from_str_radix(digits, radix).map_err(bad);
    }
    let clean: String = digits.chars().filter(|c| *c != '_').collect();
    i64::from_str_radix(&clean, radix).map_err(bad)
}

/// Puts `value` under the dotted `key` in `values`, merging with earlier dotted tables.
fn add_dotted<'a>(key: (Key<'a>, Vec<Key<'a>>), value: E<'a>, values: &mut Vec<(Key<'a>, E<'a>)>) -> Result<(), String> {
    add_parts(key.0, key.1.into_iter(), value, values)
}

fn add_parts<'a>(
    k: Key<'a>,
    mut rest: std::vec::IntoIter<Key<'a>>,
    value: E<'a>,
    values: &mut Vec<(Key<'a>, E<'a>)>,
) -> Result<(), String> {
    let next = match rest.next() {
        None => {
            values.push((k, value));
            return Ok(());
        }
        Some(n) => n,
    };
    let mut i = 0;
    while i < values.len() {
        if values[i].0.name == k.name {
            return match &mut values[i].1 {
                E::Dotted(v) => add_parts(next, rest, value, v),
                _ => Err("dotted key attempted to extend non-table type".to_string()),
            };
        }
        i += 1;
    }
    values.push((k, E::Dotted(Vec::new())));
    let last = values.len() - 1;
    match &mut values[last].1 {
        E::Dotted(v) => add_parts(next, rest, value, v),
        _ => Ok(()),
    }
}

// ---------- dates and times ----------

fn digits(b: &[u8], at: usize, n: usize) -> Option<u32> {
    let mut v = 0;
    for i in 0..n {
        let c = *b.get(at + i)?;
        if !c.is_ascii_digit() {
            return None;
        }
        v = v * 10 + (c - b'0') as u32;
    }
    Some(v)
}

/// Length of a time `HH:MM[:SS[.frac]]` at `at`, when valid.
fn time_len(b: &[u8], at: usize) -> Option<usize> {
    let h = digits(b, at, 2)?;
    if b.get(at + 2) != Some(&b':') {
        return None;
    }
    let m = digits(b, at + 3, 2)?;
    if h > 23 || m > 59 {
        return None;
    }
    let mut n = 5;
    if b.get(at + n) == Some(&b':') {
        let s = digits(b, at + n + 1, 2)?;
        if s > 60 {
            return None;
        }
        n += 3;
        if b.get(at + n) == Some(&b'.') {
            let mut f = 0;
            while b.get(at + n + 1 + f).map_or(false, |c| c.is_ascii_digit()) {
                f += 1;
            }
            if f == 0 {
                return None;
            }
            n += 1 + f;
        }
    }
    Some(n)
}

fn days_in(y: u32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Length of a TOML date, time or date-time at `at`, when one is there and nothing number-like follows.
fn datetime(b: &[u8], at: usize) -> Option<usize> {
    let mut n;
    if b.get(at + 2) == Some(&b':') {
        n = time_len(b, at)?;
    } else {
        let y = digits(b, at, 4)?;
        if b.get(at + 4) != Some(&b'-') || b.get(at + 7) != Some(&b'-') {
            return None;
        }
        let m = digits(b, at + 5, 2)?;
        let d = digits(b, at + 8, 2)?;
        if m < 1 || m > 12 || d < 1 || d > days_in(y, m) {
            return None;
        }
        n = 10;
        let sep = b.get(at + n).copied();
        let timed = match sep {
            Some(b'T' | b't') => true,
            Some(b' ') => digits(b, at + n + 1, 2).is_some() && b.get(at + n + 3) == Some(&b':'),
            _ => false,
        };
        if timed {
            n += 1 + time_len(b, at + n + 1)?;
            match b.get(at + n) {
                Some(b'Z' | b'z') => n += 1,
                Some(b'+' | b'-') => {
                    let oh = digits(b, at + n + 1, 2)?;
                    if b.get(at + n + 3) != Some(&b':') {
                        return None;
                    }
                    let om = digits(b, at + n + 4, 2)?;
                    if oh > 23 || om > 59 {
                        return None;
                    }
                    n += 6;
                }
                _ => {}
            }
        }
    }
    match b.get(at + n) {
        Some(&c) if is_keylike(c) || matches!(c, b'.' | b':' | b'+') => None,
        _ => Some(n),
    }
}

// ---------- second pass: raw tables into values, as toml-span's deserializer ----------

type Header<'a> = Vec<Cow<'a, str>>;

struct Builder<'a> {
    names: Names,
    raw: Vec<Raw<'a>>,
    exact: HashMap<Header<'a>, Vec<usize>>,
    under: HashMap<Header<'a>, Vec<usize>>,
}

/// One shared string per distinct key name.
#[derive(Default)]
struct Names {
    map: HashMap<String, Rc<String>>,
}

impl Names {
    fn get(&mut self, k: &str) -> Rc<String> {
        if let Some(r) = self.map.get(k) {
            return r.clone();
        }
        let r = Rc::new(k.to_string());
        self.map.insert(k.to_string(), r.clone());
        r
    }
}

/// A table being built: entries with the position of their key; big tables get an index.
#[derive(Default)]
struct Table<'a> {
    entries: Vec<(Cow<'a, str>, usize, Value)>,
    index: Option<HashSet<Cow<'a, str>>>,
}

const INDEX_AT: usize = 16;

impl<'a> Table<'a> {
    fn has(&self, k: &str) -> bool {
        match &self.index {
            Some(ix) => ix.contains(k),
            None => self.entries.iter().any(|e| e.0 == k),
        }
    }

    fn put(&mut self, k: Cow<'a, str>, pos: usize, v: Value) {
        if let Some(ix) = &mut self.index {
            ix.insert(k.clone());
        } else if self.entries.len() >= INDEX_AT {
            let mut ix: HashSet<Cow<'a, str>> = self.entries.iter().map(|e| e.0.clone()).collect();
            ix.insert(k.clone());
            self.index = Some(ix);
        }
        self.entries.push((k, pos, v));
    }

    fn insert(&mut self, k: Key<'a>, v: E<'a>, names: &mut Names) -> Result<(), String> {
        if self.has(&k.name) {
            return Err(format!("duplicate key: `{}`", k.name));
        }
        let v = to_value(v, names)?;
        self.put(k.name, k.pos, v);
        Ok(())
    }

    fn finish(mut self, names: &mut Names) -> Value {
        if !self.entries.windows(2).all(|w| w[0].1 < w[1].1) {
            self.entries.sort_by_key(|e| e.1);
        }
        let mut m = Map::with_capacity(self.entries.len());
        for (k, _, v) in self.entries {
            m.insert(names.get(&k), v);
        }
        Value::obj(m)
    }
}

fn in_range<'s>(list: Option<&'s Vec<usize>>, r: &Range<usize>) -> &'s [usize] {
    match list {
        Some(l) => {
            let a = l.partition_point(|i| *i < r.start);
            let b = l.partition_point(|i| *i < r.end);
            &l[a..b]
        }
        None => &[],
    }
}

impl<'a> Builder<'a> {
    fn new(raw: Vec<Raw<'a>>) -> Builder<'a> {
        let mut exact: HashMap<Header<'a>, Vec<usize>> = HashMap::new();
        let mut under: HashMap<Header<'a>, Vec<usize>> = HashMap::new();
        let mut h: Header<'a> = Vec::new();
        for (i, t) in raw.iter().enumerate() {
            h.clear();
            for len in 0..=t.header.len() {
                let list = if len == t.header.len() { &mut exact } else { &mut under };
                match list.get_mut(h.as_slice()) {
                    Some(l) => l.push(i),
                    None => {
                        list.insert(h.clone(), vec![i]);
                    }
                }
                if len < t.header.len() {
                    h.push(t.header[len].name.clone());
                }
            }
        }
        Builder { names: Names::default(), raw, exact, under }
    }

    fn header_of(&self, idx: usize, depth: usize) -> Header<'a> {
        if depth == 0 {
            return Vec::new();
        }
        self.raw[idx].header[..depth].iter().map(|k| k.name.clone()).collect()
    }

    fn entry(&mut self, idx: usize, depth: usize, range: Range<usize>, extra: Vec<(Key<'a>, E<'a>)>) -> Result<Value, String> {
        let header = self.header_of(idx, depth);
        let matching: Vec<usize> = in_range(self.exact.get(header.as_slice()), &range).to_vec();
        let is_array = !matching.is_empty() && matching.iter().all(|i| self.raw[*i].array);
        if is_array {
            if idx < matching[0] {
                return Err("table redefined as array".to_string());
            }
            let mut arr = Vec::with_capacity(matching.len());
            for (i, &e) in matching.iter().enumerate() {
                let end = matching.get(i + 1).copied().unwrap_or(range.end);
                let values = self.raw[e].values.take().unwrap_or_default();
                arr.push(self.as_table(&header, e..end, values)?);
            }
            Ok(Value::arr(arr))
        } else {
            if matching.len() > 1 {
                let name = header.last().map_or("", |n| n);
                return Err(format!("redefinition of table `{}`", name));
            }
            let mut values = match matching.first() {
                Some(&i) => self.raw[i].values.take().unwrap_or_default(),
                None => Vec::new(),
            };
            values.extend(extra);
            self.as_table(&header, range, values)
        }
    }

    fn as_table(&mut self, header: &[Cow<'a, str>], range: Range<usize>, values: Vec<(Key<'a>, E<'a>)>) -> Result<Value, String> {
        let mut table = Table::default();
        let mut dotted: BTreeMap<Cow<'a, str>, (Key<'a>, Vec<(Key<'a>, E<'a>)>)> = BTreeMap::new();
        for (k, v) in values {
            match v {
                E::Dotted(t) => {
                    dotted.insert(k.name.clone(), (k, t));
                }
                v => table.insert(k, v, &mut self.names)?,
            }
        }
        let subs: Vec<usize> = in_range(self.under.get(header), &range).to_vec();
        for sub in subs {
            if self.raw[sub].values.is_none() {
                continue;
            }
            let sub_len = self.raw[sub].header.len();
            let (name, pos) = {
                let k = &self.raw[sub].header[header.len()];
                (k.name.clone(), k.pos)
            };
            let extra = match dotted.remove(&name) {
                Some(_) if sub_len == header.len() + 1 => return Err(format!("duplicate key: `{}`", name)),
                Some((_, entries)) => entries,
                None => Vec::new(),
            };
            if table.has(&name) {
                return Err(format!("duplicate key: `{}`", name));
            }
            let v = self.entry(sub, header.len() + 1, range.clone(), extra)?;
            table.put(name, pos, v);
        }
        for (_, (k, t)) in dotted {
            table.insert(k, E::Dotted(t), &mut self.names)?;
        }
        Ok(table.finish(&mut self.names))
    }
}

fn to_value(e: E, names: &mut Names) -> Result<Value, String> {
    Ok(match e {
        E::Int(i) => int_value(i),
        E::Float(f) => float_value(f),
        E::Bool(b) => Value::from_bool(b),
        E::Str(s) => match s {
            Cow::Borrowed(s) => Value::str(s),
            Cow::Owned(s) => Value::string(s),
        },
        E::Date(s) => Value::str(s),
        E::Arr(a) => {
            let mut out = Vec::with_capacity(a.len());
            for x in a {
                out.push(to_value(x, names)?);
            }
            Value::arr(out)
        }
        E::Inline(t) | E::Dotted(t) => {
            let mut table = Table::default();
            for (k, v) in t {
                table.insert(k, v, names)?;
            }
            table.finish(names)
        }
    })
}

fn int_value(i: i64) -> Value {
    if i.unsigned_abs() <= 1 << 53 {
        return Value::Num(i as f64);
    }
    number_text(&i.to_string(), i as f64)
}

/// A float that prints as jaq prints it (`1.0`, `1000.0`); with an exponent, as jq prints a double (`1e+300`).
fn float_value(x: f64) -> Value {
    if !x.is_finite() {
        return Value::Num(x);
    }
    let t = float_text(x);
    if t.contains('e') {
        return Value::Num(x);
    }
    number_text(&t, x)
}

fn number_text(t: &str, x: f64) -> Value {
    match crate::num::scan_number(t.as_bytes(), true) {
        Some(tok) => crate::json::token_value(tok),
        None => Value::Num(x),
    }
}

/// Formats a finite float as the ryu crate's `format_finite` does.
pub fn float_text(x: f64) -> String {
    let mut out = String::new();
    if x.is_sign_negative() {
        out.push('-');
    }
    if x == 0.0 {
        out.push_str("0.0");
        return out;
    }
    // `{:e}` gives the shortest round-trip digits: "d.ddde-x".
    let sci = format!("{:e}", x.abs());
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let d: String = mant.chars().filter(|c| *c != '.').collect();
    let len = d.len() as i32;
    let kk = exp + 1;
    let k = kk - len;
    if 0 <= k && kk <= 16 {
        out.push_str(&d);
        for _ in 0..k {
            out.push('0');
        }
        out.push_str(".0");
    } else if 0 < kk && kk <= 16 {
        out.push_str(&d[..kk as usize]);
        out.push('.');
        out.push_str(&d[kk as usize..]);
    } else if -5 < kk && kk <= 0 {
        out.push_str("0.");
        for _ in 0..-kk {
            out.push('0');
        }
        out.push_str(&d);
    } else {
        out.push_str(&d[..1]);
        if len > 1 {
            out.push('.');
            out.push_str(&d[1..]);
        }
        out.push('e');
        out.push_str(&(kk - 1).to_string());
    }
    out
}

fn parse_doc(text: &str) -> Result<Value, String> {
    let mut p = Parser { t: Lexer::new(text), depth: 0 };
    let raw = p.tables()?;
    let n = raw.len();
    let mut b = Builder::new(raw);
    b.entry(0, 0, 0..n, Vec::new())
}

// ---------- writing ----------

/// Finds the first value TOML can't hold, in jaq's order.
fn check(v: &Value) -> Result<(), String> {
    match v {
        Value::Null => Err("could not encode null as TOML value".to_string()),
        Value::Bytes(_) => Err(format!("could not encode {} as TOML value", crate::jaq::show(v))),
        Value::Arr(a) => {
            for x in a.iter() {
                check(x)?;
            }
            Ok(())
        }
        Value::Obj(m) => {
            for (_, x) in m.entries() {
                check(x)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn is_table_array(a: &[Value]) -> bool {
    !a.is_empty() && a.iter().all(|x| matches!(x, Value::Obj(_)))
}

fn write_key(k: &str, out: &mut String) {
    if !k.is_empty() && k.bytes().all(is_keylike) {
        out.push_str(k);
    } else {
        write_string(k, out);
    }
}

fn write_path(path: &[&str], out: &mut String) {
    for (i, k) in path.iter().enumerate() {
        if i > 0 {
            out.push('.');
        }
        write_key(k, out);
    }
}

/// A basic string; control characters and DEL are escaped as jaq does.
fn write_string(s: &str, out: &mut String) {
    out.push('"');
    let b = s.as_bytes();
    let mut start = 0;
    for (i, &c) in b.iter().enumerate() {
        let esc = match c {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            b'\n' => "\\n",
            b'\t' => "\\t",
            b'\r' => "\\r",
            0x08 => "\\b",
            0x0c => "\\f",
            0x00..=0x1f | 0x7f => "",
            _ => continue,
        };
        out.push_str(&s[start..i]);
        if esc.is_empty() {
            out.push_str(&format!("\\u{:04x}", c));
        } else {
            out.push_str(esc);
        }
        start = i + 1;
    }
    out.push_str(&s[start..]);
    out.push('"');
}

fn write_inline(v: &Value, out: &mut String) {
    match v {
        Value::True => out.push_str("true"),
        Value::False => out.push_str("false"),
        Value::Arr(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_inline(x, out);
            }
            out.push(']');
        }
        Value::Obj(m) => {
            out.push('{');
            for (i, (k, x)) in m.entries().iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_key(k, out);
                out.push_str(" = ");
                write_inline(x, out);
            }
            out.push('}');
        }
        Value::Null => {}
        _ => match v.as_str() {
            Some(s) => write_string(s, out),
            None => write_number(v, out),
        },
    }
}

fn write_number(v: &Value, out: &mut String) {
    let x = v.as_f64().unwrap_or(0.0);
    if x.is_nan() {
        out.push_str("nan");
    } else if x == f64::INFINITY {
        out.push_str("inf");
    } else if x == f64::NEG_INFINITY {
        out.push_str("-inf");
    } else {
        crate::json::dump_number(v, out);
    }
}

fn write_table<'v>(path: &mut Vec<&'v str>, m: &'v Map, out: &mut String) {
    let mut tables: Vec<(bool, &'v str, &'v Map)> = Vec::new();
    let mut newline = !path.is_empty();
    for (k, v) in m.entries() {
        match v {
            Value::Obj(o) => tables.push((false, k.as_str(), o)),
            Value::Arr(a) if is_table_array(a) => {
                for x in a.iter() {
                    if let Value::Obj(o) = x {
                        tables.push((true, k.as_str(), o));
                    }
                }
            }
            _ => {
                newline = true;
                write_key(k, out);
                out.push_str(" = ");
                write_inline(v, out);
                out.push('\n');
            }
        }
    }
    for (array, k, t) in tables {
        path.push(k);
        if std::mem::replace(&mut newline, true) {
            out.push('\n');
        }
        out.push_str(if array { "[[" } else { "[" });
        write_path(path, out);
        out.push_str(if array { "]]\n" } else { "]\n" });
        write_table(path, t, out);
        path.pop();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn json(text: &str) -> String {
        match parse(text) {
            Ok(v) => v.iter().map(crate::json::to_json).collect::<Vec<_>>().join("\n"),
            Err(e) => format!("error: {}", e),
        }
    }

    fn toml(v: &str) -> String {
        let v = crate::json::parse_one(v).unwrap();
        let mut out = String::new();
        match write(&v, &mut out) {
            Ok(()) => out,
            Err(e) => format!("error: {}", e),
        }
    }

    #[test]
    fn scalars() {
        assert_eq!(json("a = 1\nb = 1.0\nc = 1e3\nd = 0x1F\ne = 'x'\nf = true"), r#"{"a":1,"b":1.0,"c":1000.0,"d":31,"e":"x","f":true}"#);
        assert_eq!(json("a = 9223372036854775807"), r#"{"a":9223372036854775807}"#);
        assert_eq!(json("a = 1979-05-27T07:32:00Z\nb = 07:32\nc = 1979-05-27"), r#"{"a":"1979-05-27T07:32:00Z","b":"07:32","c":"1979-05-27"}"#);
        assert_eq!(json(""), "{}");
    }

    #[test]
    fn errors() {
        assert_eq!(json("a = 1\na = 2"), "error: duplicate key: `a`");
        assert_eq!(json("[a]\n[a]"), "error: redefinition of table `a`");
        assert_eq!(json("a = +0x1"), "error: invalid number");
        assert_eq!(json("a = \"x"), "error: unterminated string");
        assert_eq!(json("a = 1979-13-01"), "error: invalid number");
    }

    #[test]
    fn order() {
        assert_eq!(json("a.x = 1\nz = 2\n[a.b]"), r#"{"z":2,"a":{"x":1,"b":{}}}"#);
        assert_eq!(json("[x.y]\n[x]\nq = 1"), r#"{"x":{"y":{},"q":1}}"#);
    }

    #[test]
    fn floats() {
        assert_eq!(float_text(1e300), "1e300");
        assert_eq!(float_text(5e-324), "5e-324");
        assert_eq!(float_text(0.0001), "0.0001");
        assert_eq!(float_text(1.5e16), "1.5e16");
        assert_eq!(float_text(1e15), "1000000000000000.0");
        assert_eq!(float_text(-0.0), "-0.0");
    }

    #[test]
    fn writing() {
        assert_eq!(toml(r#"{"a":1,"b":{"c":[{"d":1},{}]},"e":"x\u0001"}"#), "a = 1\ne = \"x\\u0001\"\n\n[b]\n\n[[b.c]]\nd = 1\n\n[[b.c]]\n");
        assert_eq!(toml("[1]"), "error: TOML root must be an object, found: [1]");
        assert_eq!(toml(r#"{"a":[null]}"#), "error: could not encode null as TOML value");
        assert_eq!(toml(r#"{"":1}"#), "\"\" = 1\n");
    }

    /// How many fuzz cases to run: `RJQ_FUZZ` or 20000.
    pub fn fuzz_count() -> usize {
        std::env::var("RJQ_FUZZ").ok().and_then(|n| n.parse().ok()).unwrap_or(20000)
    }

    /// Random edits of `seeds`; a panic or a slow input fails.
    pub fn fuzz(seeds: &[&str], n: usize, f: &dyn Fn(&str)) {
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let alphabet: &[u8] = b"<>/=\"'![]{}#.,:+-_ \n\r\t\\abcxyz019eEtfnu?&;%";
        for _ in 0..n {
            let mut b: Vec<u8> = seeds[(rnd() % seeds.len() as u64) as usize].as_bytes().to_vec();
            for _ in 0..1 + rnd() % 4 {
                let at = if b.is_empty() { 0 } else { (rnd() % b.len() as u64) as usize };
                let c = alphabet[(rnd() % alphabet.len() as u64) as usize];
                match rnd() % 4 {
                    0 if !b.is_empty() => b[at] = c,
                    1 => b.insert(at, c),
                    2 if !b.is_empty() => {
                        b.remove(at);
                    }
                    _ => b.truncate(at),
                }
            }
            let s = String::from_utf8_lossy(&b).into_owned();
            let t = std::time::Instant::now();
            f(&s);
            assert!(t.elapsed().as_secs() < 2, "slow input: {:?}", s);
        }
    }

    const SEEDS: &[&str] = &[
        "a = 1\nb = 'x'\n[t]\nc = [1, 2.5, \"s\\u0041\"]\n[[arr]]\nd = {e = true, f.g = 1e3}\n",
        "x.y.z = 0x1F\n\"q k\" = '''\nml\n'''\n[a.b]\n[a]\nc = 1979-05-27T07:32:00Z\nt = 07:32:00.5\n",
        "s = \"\"\"\\\n  a\\tb\"\"\"\n[[x]]\n[x.y]\n[[x]]\nn = -inf\nm = +nan\no = 0b1010\np = 0o17\n",
    ];

    #[test]
    fn fuzzed() {
        // Whatever reads must write as TOML that reads back to the same value.
        fuzz(SEEDS, fuzz_count(), &|s| {
            if let Ok(v) = parse(s) {
                let mut out = String::new();
                if write(&v[0], &mut out).is_ok() {
                    let back = parse(&out).expect(&out);
                    // Tables come after plain keys, so compare with keys sorted.
                    let mut style = crate::json::Style::compact();
                    style.sort_keys = true;
                    let (mut a, mut b) = (String::new(), String::new());
                    crate::json::dump(&back[0], &style, &mut a);
                    crate::json::dump(&v[0], &style, &mut b);
                    assert_eq!(a, b, "{}", out);
                }
            }
        });
    }
}
