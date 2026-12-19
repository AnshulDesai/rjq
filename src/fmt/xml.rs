//! XML for `--from xml` and `--to xml`, as jaq 3.2: elements are `{"t", "a", "c"}` objects and other
//! nodes `{"xmldecl"|"doctype"|"pi"|"cdata"|"comment": ...}`; text stays raw, entities and all.
use crate::value::{Map, Value};
use std::collections::HashMap;
use std::rc::Rc;

/// Every top-level node in `text`, in order.
pub fn parse(text: &str) -> Result<Vec<Value>, String> {
    let (vals, err) = parse_partial(text);
    match err {
        Some(e) => Err(e),
        None => Ok(vals),
    }
}

/// The nodes before the first error, and that error: jaq prints those nodes, then fails.
pub fn parse_partial(text: &str) -> (Vec<Value>, Option<String>) {
    let mut b = Builder::new(text);
    let mut out = Vec::new();
    loop {
        match b.toks.next() {
            None => return (out, None),
            Some(Err(e)) => return (out, Some(e.show(text))),
            Some(Ok(t)) => match b.node(t) {
                Ok(v) => out.push(v),
                Err(e) => return (out, Some(e.show(text))),
            },
        }
    }
}

/// Appends `v` as XML to `out`; nothing is appended on error.
pub fn write(v: &Value, out: &mut String) -> Result<(), String> {
    check(v)?;
    write_node(v, out);
    Ok(())
}

// ---------- errors ----------

/// Why a token failed, as xmlparser's `StreamError`; positions are byte offsets.
enum Cause {
    Eof,
    InvalidName,
    NonXmlChar(char, usize),
    InvalidChar(u8, u8, usize),
    InvalidCharMultiple(u8, &'static [u8], usize),
    InvalidQuote(u8, usize),
    InvalidSpace(u8, usize),
    InvalidString(&'static str, usize),
    InvalidExternalId,
    CommentData,
    CommentEnd,
    CharData,
}

enum Err {
    /// What was being read ("invalid element"), where it started, and why it failed.
    Token(&'static str, usize, Cause),
    Unknown(usize),
    /// Open tag (name, position) and the mismatched close tag, or `None` at end of input.
    Unclosed(String, usize, Option<(String, usize)>),
    /// An element nested deeper than `MAX_DEPTH`, at this position.
    Deep(usize),
}

/// Elements nest at most this deep, as jq limits JSON; jaq has no limit but overflows its stack sooner.
const MAX_DEPTH: usize = crate::json::MAX_DEPTH;

/// Line:column of byte offset `pos`, both from 1, columns in characters.
fn text_pos(s: &str, pos: usize) -> String {
    let pos = pos.min(s.len());
    let before = &s.as_bytes()[..pos];
    let row = 1 + before.iter().filter(|c| **c == b'\n').count();
    let line_start = before.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
    let col = 1 + s[line_start..pos].chars().count();
    format!("{}:{}", row, col)
}

fn byte_char(c: u8) -> char {
    c as char
}

impl Cause {
    fn show(&self, s: &str) -> String {
        match self {
            Cause::Eof => "unexpected end of stream".to_string(),
            Cause::InvalidName => "invalid name token".to_string(),
            Cause::NonXmlChar(c, p) => format!("a non-XML character {:?} found at {}", c, text_pos(s, *p)),
            Cause::InvalidChar(a, e, p) => {
                format!("expected '{}' not '{}' at {}", byte_char(*e), byte_char(*a), text_pos(s, *p))
            }
            Cause::InvalidCharMultiple(a, es, p) => {
                let list: Vec<String> = es.iter().map(|e| format!("'{}'", byte_char(*e))).collect();
                format!("expected {} not '{}' at {}", list.join(", "), byte_char(*a), text_pos(s, *p))
            }
            Cause::InvalidQuote(c, p) => format!("expected quote mark not '{}' at {}", byte_char(*c), text_pos(s, *p)),
            Cause::InvalidSpace(c, p) => format!("expected space not '{}' at {}", byte_char(*c), text_pos(s, *p)),
            Cause::InvalidString(e, p) => format!("expected '{}' at {}", e, text_pos(s, *p)),
            Cause::InvalidExternalId => "invalid ExternalID".to_string(),
            Cause::CommentData => "'--' is not allowed in comments".to_string(),
            Cause::CommentEnd => "comment cannot end with '-'".to_string(),
            Cause::CharData => "']]>' is not allowed inside a character data".to_string(),
        }
    }
}

impl Err {
    fn show(&self, s: &str) -> String {
        match self {
            Err::Token(what, p, c) => format!("{} at {} cause {}", what, text_pos(s, *p), c.show(s)),
            Err::Unknown(p) => format!("unknown token at {}", text_pos(s, *p)),
            Err::Deep(p) => format!("elements nest deeper than {} at {}", MAX_DEPTH, text_pos(s, *p)),
            Err::Unclosed(t, p, None) => {
                format!("expected closing tag for {} (at {}), found end of file", t, text_pos(s, *p))
            }
            Err::Unclosed(t, p, Some((c, q))) => format!(
                "expected closing tag for {} (at {}), found {} (at {})",
                t,
                text_pos(s, *p),
                c,
                text_pos(s, *q)
            ),
        }
    }
}

// ---------- characters ----------

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r')
}

fn is_name_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b':' | b'_' | b'-' | b'.')
}

fn is_name_start(c: char) -> bool {
    let u = c as u32;
    if u <= 128 {
        return c.is_ascii_alphabetic() || c == ':' || c == '_';
    }
    matches!(u,
        0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x2FF | 0x370..=0x37D | 0x37F..=0x1FFF
        | 0x200C..=0x200D | 0x2070..=0x218F | 0x2C00..=0x2FEF | 0x3001..=0xD7FF
        | 0xF900..=0xFDCF | 0xFDF0..=0xFFFD | 0x10000..=0xEFFFF)
}

fn is_name_char(c: char) -> bool {
    let u = c as u32;
    if u <= 128 {
        return u < 128 && is_name_byte(u as u8);
    }
    u == 0xB7 || matches!(u, 0x300..=0x36F | 0x203F..=0x2040) || is_name_start(c)
}

fn is_xml_char(c: char) -> bool {
    let u = c as u32;
    if u < 0x20 {
        return is_space(u as u8);
    }
    u != 0xFFFE && u != 0xFFFF
}

// ---------- tokens ----------

#[derive(Clone, Copy, PartialEq)]
enum State {
    Declaration,
    AfterDeclaration,
    Dtd,
    AfterDtd,
    Elements,
    Attributes,
    AfterElements,
    End,
}

enum Tok<'a> {
    Decl(&'a str, Option<&'a str>, Option<bool>),
    Pi(&'a str, Option<&'a str>),
    Comment(&'a str),
    /// Name, external id text, and the byte offset after `[` (for `DtdStart`) or `None`.
    Dtd(&'a str, Option<String>, Option<usize>, usize),
    DtdEnd(usize),
    Entity,
    /// The name and where it starts.
    Start(&'a str, usize),
    Attr(&'a str, &'a str),
    Open,
    Empty,
    Close(&'a str, usize),
    Text(&'a str),
    Cdata(&'a str),
}

type R<T> = Result<T, Cause>;

#[derive(Clone, Copy)]
struct Stream<'a> {
    s: &'a str,
    b: &'a [u8],
    pos: usize,
}

impl<'a> Stream<'a> {
    fn at_end(&self) -> bool {
        self.pos >= self.b.len()
    }

    fn curr(&self) -> R<u8> {
        self.b.get(self.pos).copied().ok_or(Cause::Eof)
    }

    fn starts_with(&self, t: &[u8]) -> bool {
        self.b[self.pos..].starts_with(t)
    }

    fn starts_with_space(&self) -> bool {
        self.b.get(self.pos).map_or(false, |c| is_space(*c))
    }

    fn skip_spaces(&mut self) {
        while self.starts_with_space() {
            self.pos += 1;
        }
    }

    fn consume_spaces(&mut self) -> R<()> {
        let c = self.curr()?;
        if !is_space(c) {
            return Err(Cause::InvalidSpace(c, self.pos));
        }
        self.skip_spaces();
        Ok(())
    }

    fn consume_byte(&mut self, c: u8) -> R<()> {
        let cur = self.curr()?;
        if cur != c {
            return Err(Cause::InvalidChar(cur, c, self.pos));
        }
        self.pos += 1;
        Ok(())
    }

    fn skip_string(&mut self, t: &'static str) -> R<()> {
        if !self.starts_with(t.as_bytes()) {
            return Err(Cause::InvalidString(t, self.pos));
        }
        self.pos += t.len();
        Ok(())
    }

    fn consume_bytes(&mut self, f: impl Fn(u8) -> bool) -> &'a str {
        let start = self.pos;
        while let Some(&c) = self.b.get(self.pos) {
            if !f(c) {
                break;
            }
            self.pos += 1;
        }
        &self.s[start..self.pos]
    }

    /// Takes characters while `f` holds, failing on a character XML does not allow.
    fn consume_chars(&mut self, f: impl Fn(&Stream, char) -> bool) -> R<&'a str> {
        let start = self.pos;
        while let Some(c) = self.s[self.pos..].chars().next() {
            if !is_xml_char(c) {
                return Err(Cause::NonXmlChar(c, self.pos));
            }
            if !f(self, c) {
                break;
            }
            self.pos += c.len_utf8();
        }
        Ok(&self.s[start..self.pos])
    }

    /// Text up to the next `<`, checked byte by byte for speed.
    fn consume_text(&mut self) -> R<&'a str> {
        let start = self.pos;
        let b = self.b;
        let mut i = self.pos;
        while i < b.len() {
            let c = b[i];
            if c == b'<' {
                break;
            }
            if c < 0x20 && !is_space(c) {
                return Err(Cause::NonXmlChar(c as char, i));
            }
            if c == 0xEF && b.get(i + 1) == Some(&0xBF) && matches!(b.get(i + 2), Some(0xBE | 0xBF)) {
                let ch = if b[i + 2] == 0xBE { '\u{FFFE}' } else { '\u{FFFF}' };
                return Err(Cause::NonXmlChar(ch, i));
            }
            i += 1;
        }
        self.pos = i;
        Ok(&self.s[start..i])
    }

    fn consume_name(&mut self) -> R<&'a str> {
        let start = self.pos;
        let mut it = self.s[self.pos..].chars();
        if let Some(c) = it.next() {
            if !is_name_start(c) {
                return Err(Cause::InvalidName);
            }
            self.pos += c.len_utf8();
        }
        for c in it {
            if !is_name_char(c) {
                break;
            }
            self.pos += c.len_utf8();
        }
        if self.pos == start {
            return Err(Cause::InvalidName);
        }
        Ok(&self.s[start..self.pos])
    }

    /// A `prefix:local` or `local` name, returned whole.
    fn consume_qname(&mut self) -> R<&'a str> {
        let start = self.pos;
        let mut split = None;
        while let Some(&b) = self.b.get(self.pos) {
            if b < 128 {
                if b == b':' {
                    if split.is_some() {
                        return Err(Cause::InvalidName);
                    }
                    split = Some(self.pos);
                    self.pos += 1;
                } else if is_name_byte(b) {
                    self.pos += 1;
                } else {
                    break;
                }
            } else {
                match self.s[self.pos..].chars().next() {
                    Some(c) if is_name_char(c) => self.pos += c.len_utf8(),
                    _ => break,
                }
            }
        }
        let (prefix, local) = match split {
            Some(i) => (&self.s[start..i], &self.s[i + 1..self.pos]),
            None => ("", &self.s[start..self.pos]),
        };
        if let Some(c) = prefix.chars().next() {
            if !is_name_start(c) {
                return Err(Cause::InvalidName);
            }
        }
        match local.chars().next() {
            // An empty prefix (`<:a>`) is dropped, as jaq shows the tag.
            Some(c) if is_name_start(c) => Ok(if prefix.is_empty() { local } else { &self.s[start..self.pos] }),
            _ => Err(Cause::InvalidName),
        }
    }

    fn consume_eq(&mut self) -> R<()> {
        self.skip_spaces();
        self.consume_byte(b'=')?;
        self.skip_spaces();
        Ok(())
    }

    fn consume_quote(&mut self) -> R<u8> {
        let c = self.curr()?;
        if c == b'\'' || c == b'"' {
            self.pos += 1;
            Ok(c)
        } else {
            Err(Cause::InvalidQuote(c, self.pos))
        }
    }
}

struct Tokens<'a> {
    s: Stream<'a>,
    state: State,
    depth: usize,
}

fn tok_err(what: &'static str, start: usize) -> impl Fn(Cause) -> Err {
    move |c| Err::Token(what, start, c)
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str) -> Tokens<'a> {
        let mut s = Stream { s: text, b: text.as_bytes(), pos: 0 };
        if s.starts_with(&[0xEF, 0xBB, 0xBF]) {
            s.pos = 3;
        }
        Tokens { s, state: State::Declaration, depth: 0 }
    }

    fn next(&mut self) -> Option<Result<Tok<'a>, Err>> {
        let mut t = None;
        while !self.s.at_end() && self.state != State::End && t.is_none() {
            t = self.step();
        }
        if let Some(Err(_)) = t {
            self.s.pos = self.s.b.len();
            self.state = State::End;
        }
        t
    }

    fn pi_or_unknown(&mut self) -> Option<Result<Tok<'a>, Err>> {
        if self.s.starts_with(b"<?xml ") {
            Some(Err(Err::Unknown(self.s.pos)))
        } else {
            Some(self.pi())
        }
    }

    fn step(&mut self) -> Option<Result<Tok<'a>, Err>> {
        let start = self.s.pos;
        match self.state {
            State::Declaration => {
                self.state = State::AfterDeclaration;
                if self.s.starts_with(b"<?xml ") {
                    Some(self.decl())
                } else {
                    None
                }
            }
            State::AfterDeclaration => {
                if self.s.starts_with(b"<!DOCTYPE") {
                    let t = self.doctype();
                    match t {
                        Ok(Tok::Dtd(_, _, Some(_), _)) => self.state = State::Dtd,
                        Ok(Tok::Dtd(_, _, None, _)) => self.state = State::AfterDtd,
                        _ => {}
                    }
                    Some(t)
                } else if self.s.starts_with(b"<!--") {
                    Some(self.comment())
                } else if self.s.starts_with(b"<?") {
                    self.pi_or_unknown()
                } else if self.s.starts_with_space() {
                    self.s.skip_spaces();
                    None
                } else {
                    self.state = State::AfterDtd;
                    None
                }
            }
            State::Dtd => {
                if self.s.starts_with(b"<!ENTITY") {
                    Some(self.entity())
                } else if self.s.starts_with(b"<!--") {
                    Some(self.comment())
                } else if self.s.starts_with(b"<?") {
                    self.pi_or_unknown()
                } else if self.s.starts_with(b"]") {
                    self.s.pos += 1;
                    self.s.skip_spaces();
                    match self.s.curr() {
                        Ok(b'>') => {
                            self.state = State::AfterDtd;
                            self.s.pos += 1;
                            Some(Ok(Tok::DtdEnd(start)))
                        }
                        Ok(c) => Some(Err(Err::Token("invalid DTD", start, Cause::InvalidChar(c, b'>', self.s.pos)))),
                        Err(_) => Some(Err(Err::Token("invalid DTD", start, Cause::Eof))),
                    }
                } else if self.s.starts_with_space() {
                    self.s.skip_spaces();
                    None
                } else if self.s.starts_with(b"<!ELEMENT") || self.s.starts_with(b"<!ATTLIST") || self.s.starts_with(b"<!NOTATION")
                {
                    self.s.consume_bytes(|c| c != b'>');
                    if self.s.consume_byte(b'>').is_err() {
                        Some(Err(Err::Unknown(start)))
                    } else {
                        None
                    }
                } else {
                    Some(Err(Err::Unknown(self.s.pos)))
                }
            }
            State::AfterDtd => {
                if self.s.starts_with(b"<!--") {
                    Some(self.comment())
                } else if self.s.starts_with(b"<?") {
                    self.pi_or_unknown()
                } else if self.s.starts_with(b"<!") {
                    Some(Err(Err::Unknown(self.s.pos)))
                } else if self.s.starts_with(b"<") {
                    self.state = State::Attributes;
                    Some(self.element_start())
                } else if self.s.starts_with_space() {
                    self.s.skip_spaces();
                    None
                } else {
                    Some(Err(Err::Unknown(self.s.pos)))
                }
            }
            State::Elements => match self.s.curr() {
                Ok(b'<') => match self.s.b.get(self.s.pos + 1) {
                    Some(b'!') => {
                        if self.s.starts_with(b"<!--") {
                            Some(self.comment())
                        } else if self.s.starts_with(b"<![CDATA[") {
                            Some(self.cdata())
                        } else {
                            Some(Err(Err::Unknown(self.s.pos)))
                        }
                    }
                    Some(b'?') => self.pi_or_unknown(),
                    Some(b'/') => {
                        if self.depth > 0 {
                            self.depth -= 1;
                        }
                        self.state = if self.depth == 0 { State::AfterElements } else { State::Elements };
                        Some(self.close())
                    }
                    Some(_) => {
                        self.state = State::Attributes;
                        Some(self.element_start())
                    }
                    None => Some(Err(Err::Unknown(self.s.pos))),
                },
                Ok(_) => Some(self.text()),
                Err(_) => Some(Err(Err::Unknown(self.s.pos))),
            },
            State::Attributes => {
                let t = self.attribute();
                match t {
                    Ok(Tok::Open) => {
                        self.depth += 1;
                        self.state = State::Elements;
                    }
                    Ok(Tok::Empty) => {
                        self.state = if self.depth == 0 { State::AfterElements } else { State::Elements };
                    }
                    _ => {}
                }
                Some(t.map_err(tok_err("invalid attribute", start)))
            }
            State::AfterElements => {
                if self.s.starts_with(b"<!--") {
                    Some(self.comment())
                } else if self.s.starts_with(b"<?") {
                    self.pi_or_unknown()
                } else if self.s.starts_with_space() {
                    self.s.skip_spaces();
                    None
                } else {
                    Some(Err(Err::Unknown(self.s.pos)))
                }
            }
            State::End => None,
        }
    }

    // XMLDecl ::= '<?xml' VersionInfo EncodingDecl? SDDecl? S? '?>'
    fn decl(&mut self) -> Result<Tok<'a>, Err> {
        let start = self.s.pos;
        self.decl_inner().map_err(tok_err("invalid XML declaration", start))
    }

    fn decl_inner(&mut self) -> R<Tok<'a>> {
        fn spaces(s: &mut Stream) -> R<()> {
            if s.starts_with_space() {
                s.skip_spaces();
            } else if !s.starts_with(b"?>") && !s.at_end() {
                return Err(Cause::InvalidSpace(s.b[s.pos], s.pos));
            }
            Ok(())
        }
        let s = &mut self.s;
        s.pos += 6;
        s.skip_spaces();
        s.skip_string("version")?;
        s.consume_eq()?;
        let q = s.consume_quote()?;
        let vstart = s.pos;
        s.skip_string("1.")?;
        s.consume_bytes(|c| c.is_ascii_digit());
        let version = &s.s[vstart..s.pos];
        s.consume_byte(q)?;
        spaces(s)?;
        let mut encoding = None;
        if s.starts_with(b"encoding") {
            s.pos += 8;
            s.consume_eq()?;
            let q = s.consume_quote()?;
            encoding = Some(s.consume_bytes(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_')));
            s.consume_byte(q)?;
            spaces(s)?;
        }
        let mut standalone = None;
        if s.starts_with(b"standalone") {
            s.pos += 10;
            s.consume_eq()?;
            let q = s.consume_quote()?;
            let at = s.pos;
            standalone = match s.consume_name()? {
                "yes" => Some(true),
                "no" => Some(false),
                _ => return Err(Cause::InvalidString("yes', 'no", at)),
            };
            s.consume_byte(q)?;
        }
        s.skip_spaces();
        s.skip_string("?>")?;
        Ok(Tok::Decl(version, encoding, standalone))
    }

    // '<!--' ((Char - '-') | ('-' (Char - '-')))* '-->'
    fn comment(&mut self) -> Result<Tok<'a>, Err> {
        let start = self.s.pos;
        let s = &mut self.s;
        let r = (|| {
            s.pos += 4;
            let text = s.consume_chars(|s, c| !(c == '-' && s.starts_with(b"-->")))?;
            s.skip_string("-->")?;
            if text.contains("--") {
                return Err(Cause::CommentData);
            }
            if text.ends_with('-') {
                return Err(Cause::CommentEnd);
            }
            Ok(Tok::Comment(text))
        })();
        r.map_err(tok_err("invalid comment", start))
    }

    // PI ::= '<?' PITarget (S (Char* - (Char* '?>' Char*)))? '?>'
    fn pi(&mut self) -> Result<Tok<'a>, Err> {
        let start = self.s.pos;
        let s = &mut self.s;
        let r = (|| {
            s.pos += 2;
            let target = s.consume_name()?;
            s.skip_spaces();
            let content = s.consume_chars(|s, c| !(c == '?' && s.starts_with(b"?>")))?;
            s.skip_string("?>")?;
            Ok(Tok::Pi(target, if content.is_empty() { None } else { Some(content) }))
        })();
        r.map_err(tok_err("invalid processing instruction", start))
    }

    // doctypedecl ::= '<!DOCTYPE' S Name (S ExternalID)? S? ('[' intSubset ']' S?)? '>'
    fn doctype(&mut self) -> Result<Tok<'a>, Err> {
        let start = self.s.pos;
        let s = &mut self.s;
        let r = (|| {
            s.pos += 9;
            s.consume_spaces()?;
            let name = s.consume_name()?;
            s.skip_spaces();
            let ext = external_id(s)?;
            s.skip_spaces();
            let c = s.curr()?;
            if c != b'[' && c != b'>' {
                return Err(Cause::InvalidCharMultiple(c, b"[>", s.pos));
            }
            s.pos += 1;
            Ok(Tok::Dtd(name, ext, if c == b'[' { Some(s.pos) } else { None }, start))
        })();
        r.map_err(tok_err("invalid DTD", start))
    }

    // EntityDecl ::= '<!ENTITY' S ('%' S)? Name S EntityDef S? '>'
    fn entity(&mut self) -> Result<Tok<'a>, Err> {
        let start = self.s.pos;
        let s = &mut self.s;
        let r = (|| {
            s.pos += 8;
            s.consume_spaces()?;
            let ge = if s.b.get(s.pos) == Some(&b'%') {
                s.pos += 1;
                s.consume_spaces()?;
                false
            } else {
                true
            };
            s.consume_name()?;
            s.consume_spaces()?;
            let c = s.curr()?;
            match c {
                b'"' | b'\'' => {
                    let q = s.consume_quote()?;
                    s.consume_bytes(|c| c != q);
                    s.consume_byte(q)?;
                }
                b'S' | b'P' => {
                    if external_id(s)?.is_none() {
                        return Err(Cause::InvalidExternalId);
                    }
                    if ge {
                        s.skip_spaces();
                        if s.starts_with(b"NDATA") {
                            s.pos += 5;
                            s.consume_spaces()?;
                            skip_name(s)?;
                        }
                    }
                }
                _ => return Err(Cause::InvalidCharMultiple(c, b"\"'SP", s.pos)),
            }
            s.skip_spaces();
            s.consume_byte(b'>')?;
            Ok(Tok::Entity)
        })();
        r.map_err(tok_err("invalid DTD entity", start))
    }

    fn cdata(&mut self) -> Result<Tok<'a>, Err> {
        let start = self.s.pos;
        let s = &mut self.s;
        let r = (|| {
            s.pos += 9;
            let text = s.consume_chars(|s, c| !(c == ']' && s.starts_with(b"]]>")))?;
            s.skip_string("]]>")?;
            Ok(Tok::Cdata(text))
        })();
        r.map_err(tok_err("invalid CDATA", start))
    }

    fn element_start(&mut self) -> Result<Tok<'a>, Err> {
        let start = self.s.pos;
        self.s.pos += 1;
        let at = self.s.pos;
        match self.s.consume_qname() {
            Ok(n) => Ok(Tok::Start(n, at)),
            Err(c) => Err(Err::Token("invalid element", start, c)),
        }
    }

    fn close(&mut self) -> Result<Tok<'a>, Err> {
        let start = self.s.pos;
        let s = &mut self.s;
        let r = (|| {
            s.pos += 2;
            let at = s.pos;
            let n = s.consume_qname()?;
            s.skip_spaces();
            s.consume_byte(b'>')?;
            Ok(Tok::Close(n, at))
        })();
        r.map_err(tok_err("invalid element", start))
    }

    fn attribute(&mut self) -> R<Tok<'a>> {
        let s = &mut self.s;
        let attr_start = s.pos;
        let has_space = s.starts_with_space();
        s.skip_spaces();
        match s.curr() {
            Ok(b'/') => {
                s.pos += 1;
                s.consume_byte(b'>')?;
                return Ok(Tok::Empty);
            }
            Ok(b'>') => {
                s.pos += 1;
                return Ok(Tok::Open);
            }
            _ => {}
        }
        if !has_space {
            if !s.at_end() {
                return Err(Cause::InvalidSpace(s.b[s.pos], attr_start));
            }
            return Err(Cause::Eof);
        }
        let name = s.consume_qname()?;
        s.consume_eq()?;
        let q = s.consume_quote()?;
        let qc = q as char;
        let value = s.consume_chars(|_, c| c != qc && c != '<')?;
        s.consume_byte(q)?;
        Ok(Tok::Attr(name, value))
    }

    fn text(&mut self) -> Result<Tok<'a>, Err> {
        let start = self.s.pos;
        let r = self.s.consume_text().and_then(|t| {
            if t.contains('>') && t.contains("]]>") {
                Err(Cause::CharData)
            } else {
                Ok(Tok::Text(t))
            }
        });
        r.map_err(tok_err("invalid character data", start))
    }
}

fn skip_name(s: &mut Stream) -> R<()> {
    let mut it = s.s[s.pos..].chars();
    if let Some(c) = it.next() {
        if !is_name_start(c) {
            return Err(Cause::InvalidName);
        }
        s.pos += c.len_utf8();
    }
    for c in it {
        if !is_name_char(c) {
            break;
        }
        s.pos += c.len_utf8();
    }
    Ok(())
}

// ExternalID ::= 'SYSTEM' S SystemLiteral | 'PUBLIC' S PubidLiteral S SystemLiteral
fn external_id(s: &mut Stream) -> R<Option<String>> {
    if !(s.starts_with(b"SYSTEM") || s.starts_with(b"PUBLIC")) {
        return Ok(None);
    }
    let system = s.starts_with(b"SYSTEM");
    s.pos += 6;
    s.consume_spaces()?;
    let q = s.consume_quote()?;
    let a = s.consume_bytes(|c| c != q);
    s.consume_byte(q)?;
    if system {
        return Ok(Some(format!("SYSTEM {}", a)));
    }
    s.consume_spaces()?;
    let q = s.consume_quote()?;
    let b = s.consume_bytes(|c| c != q);
    s.consume_byte(q)?;
    Ok(Some(format!("PUBLIC {} {}", a, b)))
}

// ---------- values ----------

struct Keys {
    t: Rc<String>,
    a: Rc<String>,
    c: Rc<String>,
    cdata: Rc<String>,
    comment: Rc<String>,
}

struct Builder<'a> {
    toks: Tokens<'a>,
    keys: Keys,
    /// Attribute names seen so far, so each name is one shared string.
    names: HashMap<&'a str, Rc<String>>,
    /// Children of the open elements, innermost last; each element takes its own off the end.
    kids: Vec<Value>,
    depth: usize,
}

fn single(k: &str, v: Value) -> Value {
    single_rc(Rc::new(k.to_string()), v)
}

fn single_rc(k: Rc<String>, v: Value) -> Value {
    let mut m = Map::with_capacity(1);
    m.insert(k, v);
    Value::obj(m)
}

fn object(kvs: Vec<(&str, Option<Value>)>) -> Value {
    let mut m = Map::new();
    for (k, v) in kvs {
        if let Some(v) = v {
            m.insert(Rc::new(k.to_string()), v);
        }
    }
    Value::obj(m)
}

impl<'a> Builder<'a> {
    fn new(text: &'a str) -> Builder<'a> {
        let k = |s: &str| Rc::new(s.to_string());
        let keys = Keys { t: k("t"), a: k("a"), c: k("c"), cdata: k("cdata"), comment: k("comment") };
        Builder { toks: Tokens::new(text), keys, names: HashMap::new(), kids: Vec::new(), depth: 0 }
    }

    /// One node from its first token, reading the rest of it.
    fn node(&mut self, t: Tok<'a>) -> Result<Value, Err> {
        Ok(match t {
            Tok::Decl(version, encoding, standalone) => single(
                "xmldecl",
                object(vec![
                    ("version", Some(Value::str(version))),
                    ("encoding", encoding.map(Value::str)),
                    ("standalone", standalone.map(Value::from_bool)),
                ]),
            ),
            Tok::Pi(target, content) => single(
                "pi",
                object(vec![("target", Some(Value::str(target))), ("content", content.map(Value::str))]),
            ),
            Tok::Cdata(text) => single_rc(self.keys.cdata.clone(), Value::str(text)),
            Tok::Comment(text) => single_rc(self.keys.comment.clone(), Value::str(text)),
            Tok::Text(text) => Value::str(text),
            Tok::Start(n, at) => self.element(n, at)?,
            Tok::Dtd(name, ext, internal, start) => {
                let internal = match internal {
                    None => None,
                    Some(from) => loop {
                        match self.toks.next() {
                            None => return Err(Err::Unclosed("DOCTYPE".to_string(), start, None)),
                            Some(Err(e)) => return Err(e),
                            Some(Ok(Tok::DtdEnd(end))) => break Some(Value::str(&self.toks.s.s[from..end])),
                            Some(Ok(_)) => {}
                        }
                    },
                };
                single(
                    "doctype",
                    object(vec![("name", Some(Value::str(name))), ("external", ext.map(Value::string)), ("internal", internal)]),
                )
            }
            // The tokenizer yields these only inside an element or a DTD.
            Tok::DtdEnd(at) => return Err(Err::Unknown(at)),
            Tok::Entity | Tok::Attr(..) | Tok::Open | Tok::Empty => return Err(Err::Unknown(self.toks.s.pos)),
            Tok::Close(_, at) => return Err(Err::Unknown(at)),
        })
    }

    fn element(&mut self, name: &'a str, at: usize) -> Result<Value, Err> {
        let unclosed = |close: Option<(String, usize)>| Err::Unclosed(name.to_string(), at, close);
        let mut attrs: Option<Map> = None;
        let open = loop {
            match self.toks.next() {
                None => return Err(unclosed(None)),
                Some(Err(e)) => return Err(e),
                Some(Ok(Tok::Attr(an, v))) => {
                    let k = match self.names.get(an) {
                        Some(k) => k.clone(),
                        None => {
                            let k = Rc::new(an.to_string());
                            self.names.insert(an, k.clone());
                            k
                        }
                    };
                    attrs.get_or_insert_with(|| Map::with_capacity(2)).insert(k, Value::str(v));
                }
                Some(Ok(Tok::Open)) => break true,
                Some(Ok(Tok::Empty)) => break false,
                Some(Ok(_)) => return Err(Err::Unknown(self.toks.s.pos)),
            }
        };
        let children = if open {
            if self.depth >= MAX_DEPTH {
                return Err(Err::Deep(at));
            }
            self.depth += 1;
            let base = self.kids.len();
            loop {
                match self.toks.next() {
                    None => return Err(unclosed(None)),
                    Some(Err(e)) => return Err(e),
                    Some(Ok(Tok::Close(cn, cat))) => {
                        if cn == name {
                            self.depth -= 1;
                            let mine: Vec<Value> = self.kids.drain(base..).collect();
                            break Some(mine);
                        }
                        return Err(unclosed(Some((cn.to_string(), cat))));
                    }
                    Some(Ok(t)) => {
                        let v = self.node(t)?;
                        self.kids.push(v);
                    }
                }
            }
        } else {
            None
        };
        let mut m = Map::with_capacity(1 + attrs.is_some() as usize + children.is_some() as usize);
        m.insert(self.keys.t.clone(), Value::str(name));
        if let Some(a) = attrs {
            m.insert(self.keys.a.clone(), Value::obj(a));
        }
        if let Some(c) = children {
            m.insert(self.keys.c.clone(), Value::arr(c));
        }
        Ok(Value::obj(m))
    }
}

// ---------- writing ----------

fn invalid(what: &str, k: &str, v: &Value) -> String {
    let mut key = String::new();
    crate::json::dump_string(k, false, &mut key);
    format!("invalid entry in {} object: {{{}: {}}}", what, key, crate::json::to_json(v))
}

fn all_strings(what: &str, m: &Map) -> Result<(), String> {
    for (k, v) in m.entries() {
        if v.as_str().is_none() {
            return Err(invalid(what, k, v));
        }
    }
    Ok(())
}

/// Checks `v` maps to XML, in the order jaq does, so errors match.
fn check(v: &Value) -> Result<(), String> {
    match v {
        Value::Arr(a) => {
            for x in a.iter() {
                check(x)?;
            }
            Ok(())
        }
        Value::Obj(m) if m.contains_key("t") => {
            for (k, x) in m.entries() {
                match (k.as_str(), x) {
                    ("t", x) if x.as_str().is_some() => {}
                    ("a", Value::Obj(attrs)) => all_strings("attribute", attrs)?,
                    ("c", x) => check(x)?,
                    _ => return Err(invalid("tac", k, x)),
                }
            }
            Ok(())
        }
        Value::Obj(m) => {
            if m.len() != 1 {
                return Err(format!("expected singleton object, found: {}", crate::json::to_json(v)));
            }
            let (k, x) = &m.entries()[0];
            match (k.as_str(), x) {
                ("xmldecl", Value::Obj(o)) => {
                    for (dk, dv) in o.entries() {
                        // jaq reads `standalone` as a boolean but cannot write it back; rjq can.
                        let ok = dv.as_str().is_some() || (dk.as_str() == "standalone" && matches!(dv, Value::True | Value::False));
                        if !ok {
                            return Err(invalid("attribute", dk, dv));
                        }
                    }
                    Ok(())
                }
                ("doctype", Value::Obj(o)) if o.contains_key("name") => check_fields("doctype", o, &["name", "external", "internal"]),
                ("pi", Value::Obj(o)) if o.contains_key("target") => check_fields("pi", o, &["target", "content"]),
                ("cdata" | "comment", x) if x.as_str().is_some() => Ok(()),
                _ => Err(invalid("unknown", k, x)),
            }
        }
        _ => Ok(()),
    }
}

fn check_fields(what: &str, o: &Map, names: &[&str]) -> Result<(), String> {
    for (k, v) in o.entries() {
        if v.as_str().is_none() || !names.contains(&k.as_str()) {
            return Err(invalid(what, k, v));
        }
    }
    Ok(())
}

fn field<'v>(o: &'v Map, k: &str) -> Option<&'v str> {
    o.get(k).and_then(|v| v.as_str())
}

fn write_attrs(o: &Map, out: &mut String) {
    for (k, v) in o.entries() {
        let s = match v {
            Value::True => "yes",
            Value::False => "no",
            _ => v.as_str().unwrap_or(""),
        };
        // Values are raw text, so a value with `"` (read from a '-quoted attribute) gets ' quotes.
        let q = if s.contains('"') && !s.contains('\'') { '\'' } else { '"' };
        out.push(' ');
        out.push_str(k);
        out.push('=');
        out.push(q);
        out.push_str(s);
        out.push(q);
    }
}

fn write_node(v: &Value, out: &mut String) {
    match v {
        Value::Arr(a) => {
            for x in a.iter() {
                write_node(x, out);
            }
        }
        Value::Obj(m) if m.contains_key("t") => {
            let t = field(m, "t").unwrap_or("");
            out.push('<');
            out.push_str(t);
            if let Some(Value::Obj(a)) = m.get("a") {
                write_attrs(a, out);
            }
            match m.get("c") {
                Some(c) => {
                    out.push('>');
                    write_node(c, out);
                    out.push_str("</");
                    out.push_str(t);
                    out.push('>');
                }
                None => out.push_str("/>"),
            }
        }
        Value::Obj(m) => {
            let (k, x) = &m.entries()[0];
            match (k.as_str(), x) {
                ("xmldecl", Value::Obj(o)) => {
                    out.push_str("<?xml");
                    write_attrs(o, out);
                    out.push_str("?>");
                }
                ("doctype", Value::Obj(o)) => {
                    out.push_str("<!DOCTYPE ");
                    out.push_str(field(o, "name").unwrap_or(""));
                    if let Some(e) = field(o, "external") {
                        out.push(' ');
                        out.push_str(e);
                    }
                    if let Some(i) = field(o, "internal") {
                        out.push_str(" [");
                        out.push_str(i);
                        out.push(']');
                    }
                    out.push('>');
                }
                ("pi", Value::Obj(o)) => {
                    out.push_str("<?");
                    out.push_str(field(o, "target").unwrap_or(""));
                    if let Some(c) = field(o, "content") {
                        out.push(' ');
                        out.push_str(c);
                    }
                    out.push_str("?>");
                }
                ("cdata", x) => {
                    out.push_str("<![CDATA[");
                    out.push_str(x.as_str().unwrap_or(""));
                    out.push_str("]]>");
                }
                (_, x) => {
                    out.push_str("<!--");
                    out.push_str(x.as_str().unwrap_or(""));
                    out.push_str("-->");
                }
            }
        }
        Value::Bytes(b) => out.push_str(&crate::json::utf8_lossy(b.to_vec())),
        _ => match v.as_str() {
            Some(s) => out.push_str(s),
            None => out.push_str(&crate::json::to_json(v)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(text: &str) -> String {
        let (vals, err) = parse_partial(text);
        let mut lines: Vec<String> = vals.iter().map(crate::json::to_json).collect();
        if let Some(e) = err {
            lines.push(format!("error: {}", e));
        }
        lines.join("\n")
    }

    fn xml(v: &str) -> String {
        let v = crate::json::parse_one(v).unwrap();
        let mut out = String::new();
        match write(&v, &mut out) {
            Ok(()) => out,
            Err(e) => format!("error: {}", e),
        }
    }

    #[test]
    fn reading() {
        assert_eq!(json("<a x='1'>t &amp; <b/><![CDATA[c]]></a>"), r#"{"t":"a","a":{"x":"1"},"c":["t &amp; ",{"t":"b"},{"cdata":"c"}]}"#);
        assert_eq!(json("<?xml version=\"1.0\" standalone='no'?><!-- c --><p:e></p:e>"), "{\"xmldecl\":{\"version\":\"1.0\",\"standalone\":false}}\n{\"comment\":\" c \"}\n{\"t\":\"p:e\",\"c\":[]}");
        assert_eq!(json("<!DOCTYPE d SYSTEM \"x\" [<!ENTITY e 'v'>]><d/>"), "{\"doctype\":{\"name\":\"d\",\"external\":\"SYSTEM x\",\"internal\":\"<!ENTITY e 'v'>\"}}\n{\"t\":\"d\"}");
        assert_eq!(json(""), "");
    }

    #[test]
    fn errors() {
        assert_eq!(json("<a>x</a><b/>"), "{\"t\":\"a\",\"c\":[\"x\"]}\nerror: unknown token at 1:9");
        assert_eq!(json("<a>\n <b></c></a>"), "error: expected closing tag for b (at 2:3), found c (at 2:7)");
        assert_eq!(json("<a"), "error: expected closing tag for a (at 1:2), found end of file");
        assert_eq!(json("<a b=\"<\"/>"), "error: invalid attribute at 1:3 cause expected '\"' not '<' at 1:7");
        assert_eq!(json("<a>\u{1}</a>"), "error: invalid character data at 1:4 cause a non-XML character '\\u{1}' found at 1:4");
    }

    #[test]
    fn writing() {
        assert_eq!(xml(r#"[{"t":"a","a":{"k":"v"},"c":[1,"x<&",{"t":"b"}]},{"comment":"c"}]"#), "<a k=\"v\">1x<&<b/></a><!--c-->");
        assert_eq!(xml(r#"{"xmldecl":{"version":"1.0","standalone":true}}"#), "<?xml version=\"1.0\" standalone=\"yes\"?>");
        assert_eq!(xml(r#"{"a":1,"b":2}"#), "error: expected singleton object, found: {\"a\":1,\"b\":2}");
        assert_eq!(xml(r#"{"t":"a","x":1}"#), "error: invalid entry in tac object: {\"x\": 1}");
        assert_eq!(xml(r#"{"t":"a","a":{"q":"say \"hi\""}}"#), "<a q='say \"hi\"'/>");
    }

    const SEEDS: &[&str] = &[
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE r [<!ENTITY e \"v\"><!ELEMENT r ANY>]>\n<r a='1' p:b=\"&amp;\"><c/>text<![CDATA[<x>]]><!-- c --><?pi data?></r>",
        "<a><b x=\"1\" y='\"'><c>t</c></b><d/></a>",
        "<p:a xmlns:p=\"u\">&#65; &lt;</p:a><!-- after -->",
    ];

    #[test]
    fn fuzzed() {
        // A document that reads whole writes back as XML that reads to the same values.
        crate::fmt::toml::tests::fuzz(SEEDS, crate::fmt::toml::tests::fuzz_count(), &|s| {
            let (vals, err) = parse_partial(s);
            let all = Value::arr(vals);
            // jaq's writer can't give back external ids or a PI named "xml"; rjq writes as it does.
            let skip = s.contains("SYSTEM") || s.contains("PUBLIC") || crate::json::to_json(&all).contains("\"target\":\"xml\"");
            if err.is_none() && !skip {
                let mut out = String::new();
                write(&all, &mut out).expect(s);
                let (back, e2) = parse_partial(&out);
                assert!(e2.is_none(), "{:?} -> {:?}", s, out);
                assert_eq!(crate::json::to_json(&Value::arr(back)), crate::json::to_json(&all));
            }
        });
    }
}
