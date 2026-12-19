//! YAML reading and writing as jaq 3.2 does them. The reader follows saphyr-parser 0.0.8, jaq's YAML
//! parser, so it takes and refuses the same documents with the same messages.

use crate::json;
use crate::num;
use crate::value::{Map, Value};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// Every value in `text`, in order: one per document.
pub fn parse(text: &str) -> Result<Vec<Value>, String> {
    let (docs, err) = parse_docs(text);
    match err {
        Some(e) => Err(e),
        None => Ok(docs),
    }
}

/// The documents before the first error, and that error: jaq runs the program on each document it
/// read before it reports a later one as broken.
pub fn parse_docs(text: &str) -> (Vec<Value>, Option<String>) {
    let mut out = Vec::new();
    for d in docs(text) {
        match d {
            Ok(v) => out.push(v),
            Err(e) => return (out, Some(e)),
        }
    }
    (out, None)
}

/// The documents of `text` one at a time, so a long stream needn't sit in memory as values.
/// The iterator ends after the first error.
pub fn docs<S: Source>(text: S) -> Docs<S> {
    let p = Parser::new(text.text()).with(());
    Docs { text, p: Some(p) }
}

pub struct Docs<S> {
    text: S,
    // Kept apart from the text between documents, so the reader is built once, for `&str`.
    p: Option<Parser<()>>,
}

impl<S: Source> Iterator for Docs<S> {
    type Item = Result<Value, String>;

    fn next(&mut self) -> Option<Result<Value, String>> {
        let mut p = self.p.take()?.with(self.text.text());
        let r = p.document();
        let p = p.with(());
        match r {
            Ok(Some(v)) => {
                self.p = Some(p);
                Some(Ok(v))
            }
            Ok(None) => None,
            Err(e) => Some(Err(e)),
        }
    }
}

/// YAML text that a reader can hold: borrowed or owned.
pub trait Source {
    fn text(&self) -> &str;
}

impl Source for &str {
    #[inline(always)]
    fn text(&self) -> &str {
        self
    }
}

impl Source for String {
    fn text(&self) -> &str {
        self
    }
}

impl Source for Box<str> {
    fn text(&self) -> &str {
        self
    }
}

#[derive(Clone, Copy, Default, Debug)]
struct Mark {
    index: usize,
    line: usize,
    col: usize,
}

fn error(mark: Mark, info: &str) -> String {
    format!("{} at byte {} line {} column {}", info, mark.index, mark.line, mark.col + 1)
}

enum Tok {
    StreamStart,
    StreamEnd,
    Version,
    TagDirective(Box<(String, String)>),
    DocStart,
    DocEnd,
    BlockSeqStart,
    BlockMapStart,
    BlockEnd,
    FlowSeqStart,
    FlowSeqEnd,
    FlowMapStart,
    FlowMapEnd,
    BlockEntry,
    FlowEntry,
    Key,
    Value,
    Alias(usize, usize),
    Anchor(usize, usize),
    Tag(Box<(String, String)>),
    /// Whether the scalar is plain, and its text.
    Scalar(bool, Text),
}

/// Scalar text: a range of the input, or built text.
enum Text {
    Span(usize, usize),
    Own(String),
    Static(&'static str),
}

struct Token {
    mark: Mark,
    kind: K,
    tok: Tok,
}

impl Token {
    fn new(mark: Mark, tok: Tok) -> Token {
        Token { mark, kind: kind(&tok), tok }
    }
}

#[derive(Clone, Copy)]
struct SimpleKey {
    possible: bool,
    required: bool,
    token_number: usize,
    mark: Mark,
}

impl SimpleKey {
    fn none() -> SimpleKey {
        SimpleKey { possible: false, required: false, token_number: 0, mark: Mark::default() }
    }
}

#[derive(Clone, Copy)]
struct Indent {
    indent: isize,
    needs_block_end: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Chomp {
    Strip,
    Clip,
    Keep,
}

fn is_blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

fn is_break(c: u8) -> bool {
    c == b'\n' || c == b'\r'
}

fn is_breakz(c: u8) -> bool {
    is_break(c) || c == 0
}

fn is_blankz(c: u8) -> bool {
    is_blank(c) || is_breakz(c)
}

fn is_flow(c: u8) -> bool {
    matches!(c, b',' | b'[' | b']' | b'{' | b'}')
}

fn is_alpha(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

fn is_hex(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

fn hex(c: u8) -> u32 {
    match c {
        b'0'..=b'9' => (c - b'0') as u32,
        b'a'..=b'f' => (c - b'a' + 10) as u32,
        _ => (c - b'A' + 10) as u32,
    }
}

fn is_uri_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'-' || b"#;/?:@&=+$,_.!~*'()[]%".contains(&c)
}

fn is_tag_char(c: u8) -> bool {
    is_uri_char(c) && !is_flow(c) && c != b'!'
}

fn char_len(b: u8) -> usize {
    if b < 0x80 {
        1
    } else if b < 0xE0 {
        2
    } else if b < 0xF0 {
        3
    } else {
        4
    }
}

/// The number of characters in `b`, which holds whole UTF-8 sequences.
fn count_chars(b: &[u8]) -> usize {
    let mut n = 0;
    for &c in b {
        if c & 0xC0 != 0x80 {
            n += 1;
        }
    }
    n
}

struct Scanner<S> {
    src: S,
    pos: usize,
    mark: Mark,
    tokens: VecDeque<Token>,
    stream_start: bool,
    stream_end: bool,
    adjacent_value_at: usize,
    key_allowed: bool,
    keys: Vec<SimpleKey>,
    indent: isize,
    indents: Vec<Indent>,
    flow_level: u8,
    parsed: usize,
    available: bool,
    leading_ws: bool,
    flow_map_started: bool,
    /// For each open flow sequence: whether an implicit `key: value` mapping is open in it.
    implicit: Vec<bool>,
}

impl<S> Scanner<S> {
    /// The same scanner over `src`, which must hold the same text.
    fn with<T>(self, src: T) -> Scanner<T> {
        Scanner {
            src,
            pos: self.pos,
            mark: self.mark,
            tokens: self.tokens,
            stream_start: self.stream_start,
            stream_end: self.stream_end,
            adjacent_value_at: self.adjacent_value_at,
            key_allowed: self.key_allowed,
            keys: self.keys,
            indent: self.indent,
            indents: self.indents,
            flow_level: self.flow_level,
            parsed: self.parsed,
            available: self.available,
            leading_ws: self.leading_ws,
            flow_map_started: self.flow_map_started,
            implicit: self.implicit,
        }
    }
}

impl<S: Source> Scanner<S> {
    fn new(src: S) -> Scanner<S> {
        Scanner {
            src,
            pos: 0,
            mark: Mark { index: 0, line: 1, col: 0 },
            tokens: VecDeque::new(),
            stream_start: false,
            stream_end: false,
            adjacent_value_at: 0,
            key_allowed: true,
            keys: Vec::new(),
            indent: -1,
            indents: Vec::new(),
            flow_level: 0,
            parsed: 0,
            available: false,
            leading_ws: true,
            flow_map_started: false,
            implicit: Vec::new(),
        }
    }

    #[inline(always)]
    fn text(&self) -> &str {
        self.src.text()
    }

    #[inline(always)]
    fn bytes(&self) -> &[u8] {
        self.src.text().as_bytes()
    }

    fn at(&self, i: usize) -> u8 {
        match self.bytes().get(self.pos + i) {
            Some(c) => *c,
            None => 0,
        }
    }

    fn peek_char(&self) -> char {
        match self.text()[self.pos..].chars().next() {
            Some(c) => c,
            None => '\0',
        }
    }

    fn at_z(&self) -> bool {
        self.at(0) == 0
    }

    fn adv(&mut self) {
        if self.pos < self.bytes().len() {
            self.pos += char_len(self.bytes()[self.pos]);
        }
        self.mark.index += 1;
        self.mark.col += 1;
    }

    fn skip_blank(&mut self) {
        self.adv();
    }

    fn skip_non_blank(&mut self) {
        self.adv();
        self.leading_ws = false;
    }

    fn skip_n_non_blank(&mut self, n: usize) {
        for _ in 0..n {
            self.adv();
        }
        self.leading_ws = false;
    }

    fn skip_nl(&mut self) {
        if self.pos < self.bytes().len() {
            self.pos += 1;
        }
        self.mark.index += 1;
        self.mark.col = 0;
        self.mark.line += 1;
        self.leading_ws = true;
    }

    fn skip_linebreak(&mut self) {
        if self.at(0) == b'\r' && self.at(1) == b'\n' {
            self.skip_blank();
            self.skip_nl();
        } else if is_break(self.at(0)) {
            self.skip_nl();
        }
    }

    /// Consumes a line break, which must be next.
    fn skip_break(&mut self) {
        if self.at(0) == b'\r' && self.at(1) == b'\n' {
            self.skip_blank();
        }
        self.skip_nl();
    }

    /// Skips characters up to the next break or the end, and returns how many it skipped.
    fn skip_to_eol(&mut self) -> usize {
        let start = self.pos;
        while !is_breakz(self.at(0)) {
            self.pos += char_len(self.bytes()[self.pos]);
        }
        let n = count_chars(&self.bytes()[start..self.pos]);
        self.mark.index += n;
        self.mark.col += n;
        n
    }

    fn is_doc_start(&self) -> bool {
        self.at(0) == b'-' && self.at(1) == b'-' && self.at(2) == b'-' && self.pos + 3 <= self.bytes().len() && is_blankz(self.at(3))
    }

    fn is_doc_end(&self) -> bool {
        self.at(0) == b'.' && self.at(1) == b'.' && self.at(2) == b'.' && self.pos + 3 <= self.bytes().len() && is_blankz(self.at(3))
    }

    fn is_doc_indicator(&self) -> bool {
        self.is_doc_start() || self.is_doc_end()
    }

    fn can_be_plain(&self, in_flow: bool) -> bool {
        let c = self.at(0);
        if c == b':' {
            let nc = self.at(1);
            !(is_blankz(nc) || (in_flow && is_flow(nc)))
        } else {
            !(in_flow && is_flow(c))
        }
    }

    /// Skips spaces (and tabs, when `tabs`) and a comment after them; returns (tabs seen, spaces seen).
    fn skip_ws_to_eol(&mut self, tabs: bool) -> Result<(bool, bool), String> {
        let mut has_ws = false;
        let mut tab = false;
        loop {
            match self.at(0) {
                b' ' => has_ws = true,
                b'\t' if tabs => tab = true,
                _ => break,
            }
            self.pos += 1;
            self.mark.index += 1;
            self.mark.col += 1;
        }
        if self.at(0) == b'#' {
            if !tab && !has_ws {
                return Err(error(self.mark, "comments must be separated from other tokens by whitespace"));
            }
            self.skip_to_eol();
        }
        Ok((tab, has_ws))
    }

    fn next_token(&mut self) -> Result<Token, String> {
        if self.stream_end {
            return Err(error(self.mark, "unexpected eof"));
        }
        if !self.available {
            self.fetch_more_tokens()?;
        }
        let t = match self.tokens.pop_front() {
            Some(t) => t,
            None => return Err(error(self.mark, "did not find expected next token")),
        };
        self.available = false;
        self.parsed += 1;
        if let Tok::StreamEnd = t.tok {
            self.stream_end = true;
        }
        Ok(t)
    }

    fn fetch_more_tokens(&mut self) -> Result<(), String> {
        loop {
            let mut need_more = self.tokens.is_empty();
            if !need_more {
                self.stale_simple_keys()?;
                for (i, sk) in self.keys.iter().enumerate() {
                    if sk.possible && sk.token_number == self.parsed && !(i == 0 && !sk.required && self.doomed(sk)) {
                        need_more = true;
                        break;
                    }
                }
            }
            if !need_more {
                break;
            }
            self.fetch_next_token()?;
        }
        self.available = true;
        Ok(())
    }

    // A block-level key whose flow collection ran past its line goes stale once the collection closes,
    // so unless that is an error its tokens need not wait for it, which would hold the whole collection.
    fn doomed(&self, sk: &SimpleKey) -> bool {
        self.flow_level > 0 && self.tokens.len() > 1024 && (sk.mark.line < self.mark.line || sk.mark.index + 1024 < self.mark.index)
    }

    fn stale_simple_keys(&mut self) -> Result<(), String> {
        let mark = self.mark;
        let flow = self.flow_level;
        for sk in &mut self.keys {
            if sk.possible && flow == 0 && (sk.mark.line < mark.line || sk.mark.index + 1024 < mark.index) {
                if sk.required {
                    return Err(error(mark, "simple key expect ':'"));
                }
                sk.possible = false;
            }
        }
        Ok(())
    }

    fn fetch_next_token(&mut self) -> Result<(), String> {
        if !self.stream_start {
            self.indent = -1;
            self.stream_start = true;
            self.key_allowed = true;
            self.push(self.mark, Tok::StreamStart);
            self.keys.push(SimpleKey::none());
            return Ok(());
        }
        self.skip_to_next_token()?;
        self.stale_simple_keys()?;
        self.unroll_indent(self.mark.col as isize);
        if self.at_z() {
            return self.fetch_stream_end();
        }
        if self.mark.col == 0 {
            if self.at(0) == b'%' {
                return self.fetch_directive();
            } else if self.is_doc_start() {
                return self.fetch_document_indicator(Tok::DocStart);
            } else if self.is_doc_end() {
                self.fetch_document_indicator(Tok::DocEnd)?;
                self.skip_ws_to_eol(true)?;
                if !is_breakz(self.at(0)) {
                    return Err(error(self.mark, "invalid content after document end marker"));
                }
                return Ok(());
            }
        }
        if (self.mark.col as isize) < self.indent {
            return Err(error(self.mark, "invalid indentation"));
        }
        let c = self.at(0);
        let nc = self.at(1);
        match c {
            b'[' => self.fetch_flow_start(false),
            b'{' => self.fetch_flow_start(true),
            b']' => self.fetch_flow_end(false),
            b'}' => self.fetch_flow_end(true),
            b',' => self.fetch_flow_entry(),
            b'-' if is_blankz(nc) => self.fetch_block_entry(),
            b'?' if is_blankz(nc) => self.fetch_key(),
            b':' if is_blankz(nc) => self.fetch_value(),
            b':' if self.flow_level > 0 && (is_flow(nc) || self.mark.index == self.adjacent_value_at) => self.fetch_flow_value(),
            b'*' => self.fetch_anchor(true),
            b'&' => self.fetch_anchor(false),
            b'!' => self.fetch_tag(),
            b'|' if self.flow_level == 0 => self.fetch_block_scalar(true),
            b'>' if self.flow_level == 0 => self.fetch_block_scalar(false),
            b'\'' => self.fetch_flow_scalar(true),
            b'"' => self.fetch_flow_scalar(false),
            b'-' => self.fetch_plain_scalar(),
            b':' | b'?' if self.flow_level == 0 => self.fetch_plain_scalar(),
            b'%' | b'@' | b'`' => Err(error(self.mark, &format!("unexpected character: `{}'", c as char))),
            _ => self.fetch_plain_scalar(),
        }
    }

    fn push(&mut self, mark: Mark, tok: Tok) {
        self.tokens.push_back(Token::new(mark, tok));
    }

    /// Inserts `t` where token number `n` sits in the queue.
    fn insert_at(&mut self, n: usize, t: Token) {
        let at = n.saturating_sub(self.parsed).min(self.tokens.len());
        self.tokens.insert(at, t);
    }

    fn is_within_block(&self) -> bool {
        !self.indents.is_empty()
    }

    fn skip_to_next_token(&mut self) -> Result<(), String> {
        loop {
            match self.at(0) {
                b'\t' if self.is_within_block() && self.leading_ws && (self.mark.col as isize) < self.indent => {
                    self.skip_ws_to_eol(true)?;
                    if !is_breakz(self.at(0)) {
                        return Err(error(self.mark, "tabs disallowed within this context (block indentation)"));
                    }
                }
                b'\t' | b' ' => self.skip_blank(),
                b'\n' | b'\r' => {
                    self.skip_linebreak();
                    if self.flow_level == 0 {
                        self.key_allowed = true;
                    }
                }
                b'#' => {
                    self.skip_to_eol();
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn skip_yaml_whitespace(&mut self) -> Result<(), String> {
        let mut need_ws = true;
        loop {
            match self.at(0) {
                b' ' => {
                    self.skip_blank();
                    need_ws = false;
                }
                b'\n' | b'\r' => {
                    self.skip_linebreak();
                    if self.flow_level == 0 {
                        self.key_allowed = true;
                    }
                    need_ws = false;
                }
                b'#' => {
                    self.skip_to_eol();
                }
                _ => break,
            }
        }
        if need_ws {
            return Err(error(self.mark, "expected whitespace"));
        }
        Ok(())
    }

    fn fetch_stream_end(&mut self) -> Result<(), String> {
        if self.mark.col != 0 {
            self.mark.col = 0;
            self.mark.line += 1;
        }
        for sk in &mut self.keys {
            if sk.required && sk.possible {
                return Err(error(self.mark, "simple key expected"));
            }
            sk.possible = false;
        }
        self.unroll_indent(-1);
        self.remove_simple_key()?;
        self.key_allowed = false;
        self.push(self.mark, Tok::StreamEnd);
        Ok(())
    }

    fn fetch_directive(&mut self) -> Result<(), String> {
        self.unroll_indent(-1);
        self.remove_simple_key()?;
        self.key_allowed = false;
        let start = self.mark;
        self.skip_non_blank();
        let name_mark = self.mark;
        let name_start = self.pos;
        while is_alpha(self.at(0)) {
            self.skip_non_blank();
        }
        let name = &self.text()[name_start..self.pos];
        if name.is_empty() {
            return Err(error(name_mark, "while scanning a directive, could not find expected directive name"));
        }
        if !is_blankz(self.at(0)) {
            return Err(error(name_mark, "while scanning a directive, found unexpected non-alphabetical character"));
        }
        let tok = match name {
            "YAML" => self.scan_version_directive(start)?,
            "TAG" => self.scan_tag_directive(start)?,
            _ => {
                self.skip_to_eol();
                Tok::TagDirective(Box::new((String::new(), String::new())))
            }
        };
        self.skip_ws_to_eol(true)?;
        if !is_breakz(self.at(0)) {
            return Err(error(start, "while scanning a directive, did not find expected comment or line break"));
        }
        self.skip_linebreak();
        self.push(start, tok);
        Ok(())
    }

    fn skip_blanks(&mut self) {
        while is_blank(self.at(0)) {
            self.pos += 1;
            self.mark.index += 1;
            self.mark.col += 1;
        }
    }

    fn scan_version_directive(&mut self, mark: Mark) -> Result<Tok, String> {
        self.skip_blanks();
        self.scan_version_number(mark)?;
        if self.at(0) != b'.' {
            return Err(error(mark, "while scanning a YAML directive, did not find expected digit or '.' character"));
        }
        self.skip_non_blank();
        self.scan_version_number(mark)?;
        Ok(Tok::Version)
    }

    fn scan_version_number(&mut self, mark: Mark) -> Result<(), String> {
        let mut length = 0;
        while self.at(0).is_ascii_digit() {
            if length + 1 > 9 {
                return Err(error(mark, "while scanning a YAML directive, found extremely long version number"));
            }
            length += 1;
            self.skip_non_blank();
        }
        if length == 0 {
            return Err(error(mark, "while scanning a YAML directive, did not find expected version number"));
        }
        Ok(())
    }

    fn scan_tag_directive(&mut self, mark: Mark) -> Result<Tok, String> {
        self.skip_blanks();
        let handle = self.scan_tag_handle(true, mark)?;
        self.skip_blanks();
        let prefix = self.scan_tag_prefix(mark)?;
        if !is_blankz(self.at(0)) {
            return Err(error(mark, "while scanning TAG, did not find expected whitespace or line break"));
        }
        Ok(Tok::TagDirective(Box::new((handle, prefix))))
    }

    fn fetch_tag(&mut self) -> Result<(), String> {
        self.save_simple_key();
        self.key_allowed = false;
        let start = self.mark;
        let mut handle = String::new();
        let mut suffix;
        if self.at(1) == b'<' {
            suffix = self.scan_verbatim_tag(start)?;
        } else {
            handle = self.scan_tag_handle(false, start)?;
            if handle.len() >= 2 && handle.starts_with('!') && handle.ends_with('!') {
                suffix = self.scan_tag_suffix("", start)?;
            } else {
                suffix = self.scan_tag_suffix(&handle, start)?;
                handle = "!".to_string();
                if suffix.is_empty() {
                    handle.clear();
                    suffix = "!".to_string();
                }
            }
        }
        if is_blankz(self.at(0)) || (self.flow_level > 0 && is_flow(self.at(0))) {
            self.push(start, Tok::Tag(Box::new((handle, suffix))));
            Ok(())
        } else {
            Err(error(start, "while scanning a tag, did not find expected whitespace or line break"))
        }
    }

    fn scan_tag_handle(&mut self, directive: bool, mark: Mark) -> Result<String, String> {
        if self.at(0) != b'!' {
            return Err(error(mark, "while scanning a tag, did not find expected '!'"));
        }
        let start = self.pos;
        self.skip_non_blank();
        while is_alpha(self.at(0)) {
            self.skip_non_blank();
        }
        if self.at(0) == b'!' {
            self.skip_non_blank();
        } else if directive && self.pos - start != 1 {
            return Err(error(mark, "while parsing a tag directive, did not find expected '!'"));
        }
        Ok(self.text()[start..self.pos].to_string())
    }

    fn scan_tag_prefix(&mut self, mark: Mark) -> Result<String, String> {
        let mut s = String::new();
        if self.at(0) == b'!' {
            s.push('!');
            self.skip_non_blank();
        } else if !is_tag_char(self.at(0)) {
            return Err(error(mark, "invalid global tag character"));
        } else if self.at(0) == b'%' {
            s.push(self.scan_uri_escapes(mark)?);
        } else {
            s.push(self.at(0) as char);
            self.skip_non_blank();
        }
        self.scan_uri_chars(&mut s, mark)?;
        Ok(s)
    }

    fn scan_uri_chars(&mut self, s: &mut String, mark: Mark) -> Result<(), String> {
        while is_uri_char(self.at(0)) {
            if self.at(0) == b'%' {
                s.push(self.scan_uri_escapes(mark)?);
            } else {
                s.push(self.at(0) as char);
                self.skip_non_blank();
            }
        }
        Ok(())
    }

    fn scan_verbatim_tag(&mut self, mark: Mark) -> Result<String, String> {
        self.skip_non_blank();
        self.skip_non_blank();
        let mut s = String::new();
        self.scan_uri_chars(&mut s, mark)?;
        if self.at(0) != b'>' {
            return Err(error(mark, "while scanning a verbatim tag, did not find the expected '>'"));
        }
        self.skip_non_blank();
        Ok(s)
    }

    fn scan_tag_suffix(&mut self, head: &str, mark: Mark) -> Result<String, String> {
        let mut length = head.len();
        let mut s = String::new();
        if length > 1 {
            s.push_str(&head[1..]);
        }
        while is_tag_char(self.at(0)) {
            if self.at(0) == b'%' {
                s.push(self.scan_uri_escapes(mark)?);
            } else {
                s.push(self.at(0) as char);
                self.skip_non_blank();
            }
            length += 1;
        }
        if length == 0 {
            return Err(error(mark, "while parsing a tag, did not find expected tag URI"));
        }
        Ok(s)
    }

    // saphyr joins the escaped bytes into one number rather than decoding them as UTF-8.
    fn scan_uri_escapes(&mut self, mark: Mark) -> Result<char, String> {
        let mut width = 0;
        let mut code = 0u32;
        loop {
            let (c, nc) = (self.at(1), self.at(2));
            if !(self.at(0) == b'%' && is_hex(c) && is_hex(nc)) {
                return Err(error(mark, "while parsing a tag, found an invalid escape sequence"));
            }
            let byte = (hex(c) << 4) + hex(nc);
            if width == 0 {
                width = if byte & 0x80 == 0 {
                    1
                } else if byte & 0xE0 == 0xC0 {
                    2
                } else if byte & 0xF0 == 0xE0 {
                    3
                } else if byte & 0xF8 == 0xF0 {
                    4
                } else {
                    return Err(error(mark, "while parsing a tag, found an incorrect leading UTF-8 byte"));
                };
                code = byte;
            } else {
                if byte & 0xC0 != 0x80 {
                    return Err(error(mark, "while parsing a tag, found an incorrect trailing UTF-8 byte"));
                }
                code = (code << 8) + byte;
            }
            self.skip_n_non_blank(3);
            width -= 1;
            if width == 0 {
                break;
            }
        }
        match char::from_u32(code) {
            Some(c) => Ok(c),
            None => Err(error(mark, "while parsing a tag, found an invalid UTF-8 codepoint")),
        }
    }

    fn fetch_anchor(&mut self, alias: bool) -> Result<(), String> {
        self.save_simple_key();
        self.key_allowed = false;
        let start = self.mark;
        self.skip_non_blank();
        let s = self.pos;
        loop {
            let c = self.at(0);
            if is_blankz(c) || is_flow(c) {
                break;
            }
            if c == 0xEF && self.at(1) == 0xBB && self.at(2) == 0xBF {
                break;
            }
            self.skip_non_blank();
        }
        if s == self.pos {
            return Err(error(start, "while scanning an anchor or alias, did not find expected alphabetic or numeric character"));
        }
        self.push(start, if alias { Tok::Alias(s, self.pos) } else { Tok::Anchor(s, self.pos) });
        Ok(())
    }

    fn fetch_flow_start(&mut self, map: bool) -> Result<(), String> {
        self.save_simple_key();
        self.roll_one_col_indent();
        self.keys.push(SimpleKey::none());
        self.flow_level = match self.flow_level.checked_add(1) {
            Some(l) => l,
            None => return Err(error(self.mark, "recursion limit exceeded")),
        };
        self.key_allowed = true;
        let start = self.mark;
        self.skip_non_blank();
        if map {
            self.flow_map_started = true;
        } else {
            self.implicit.push(false);
        }
        self.skip_ws_to_eol(true)?;
        self.push(start, if map { Tok::FlowMapStart } else { Tok::FlowSeqStart });
        Ok(())
    }

    fn fetch_flow_end(&mut self, map: bool) -> Result<(), String> {
        self.remove_simple_key()?;
        if self.flow_level > 0 {
            self.flow_level -= 1;
            self.keys.pop();
        }
        self.key_allowed = false;
        if !map {
            self.end_implicit_mapping(self.mark);
            self.implicit.pop();
        }
        let start = self.mark;
        self.skip_non_blank();
        self.skip_ws_to_eol(true)?;
        if self.flow_level > 0 {
            self.adjacent_value_at = self.mark.index;
        }
        self.push(start, if map { Tok::FlowMapEnd } else { Tok::FlowSeqEnd });
        Ok(())
    }

    fn fetch_flow_entry(&mut self) -> Result<(), String> {
        self.remove_simple_key()?;
        self.key_allowed = true;
        self.end_implicit_mapping(self.mark);
        let start = self.mark;
        self.skip_non_blank();
        self.skip_ws_to_eol(true)?;
        self.push(start, Tok::FlowEntry);
        Ok(())
    }

    fn fetch_block_entry(&mut self) -> Result<(), String> {
        if self.flow_level > 0 {
            return Err(error(self.mark, "\"-\" is only valid inside a block"));
        }
        if !self.key_allowed {
            return Err(error(self.mark, "block sequence entries are not allowed in this context"));
        }
        if let Some(t) = self.tokens.back() {
            if let Tok::Anchor(..) | Tok::Tag(..) = t.tok {
                if self.mark.col == 0 && t.mark.col == 0 && self.indent > -1 {
                    return Err(error(t.mark, "invalid indentation for anchor"));
                }
            }
        }
        let mark = self.mark;
        self.skip_non_blank();
        self.roll_indent(mark.col, None, Tok::BlockSeqStart, mark);
        let (found_tabs, _) = self.skip_ws_to_eol(true)?;
        if found_tabs && self.at(0) == b'-' && is_blankz(self.at(1)) {
            return Err(error(self.mark, "'-' must be followed by a valid YAML whitespace"));
        }
        self.skip_ws_to_eol(false)?;
        if is_break(self.at(0)) || is_flow(self.at(0)) {
            self.roll_one_col_indent();
        }
        self.remove_simple_key()?;
        self.key_allowed = true;
        self.push(self.mark, Tok::BlockEntry);
        Ok(())
    }

    fn fetch_document_indicator(&mut self, t: Tok) -> Result<(), String> {
        self.unroll_indent(-1);
        self.remove_simple_key()?;
        self.key_allowed = false;
        let mark = self.mark;
        self.skip_n_non_blank(3);
        self.push(mark, t);
        Ok(())
    }

    fn fetch_block_scalar(&mut self, literal: bool) -> Result<(), String> {
        self.save_simple_key();
        self.key_allowed = true;
        let t = self.scan_block_scalar(literal)?;
        self.tokens.push_back(t);
        Ok(())
    }

    fn scan_block_scalar(&mut self, literal: bool) -> Result<Token, String> {
        let start = self.mark;
        let mut chomp = Chomp::Clip;
        let mut increment = 0usize;
        let mut indent = 0usize;
        let mut leading_blank = false;
        let mut s = String::new();
        let mut leading_break = String::new();
        let mut trailing_breaks = String::new();
        let mut chomp_break = String::new();
        self.skip_non_blank();
        self.unroll_non_block_indents();
        let c = self.at(0);
        if c == b'+' || c == b'-' {
            chomp = if c == b'+' { Chomp::Keep } else { Chomp::Strip };
            self.skip_non_blank();
            if self.at(0).is_ascii_digit() {
                if self.at(0) == b'0' {
                    return Err(error(start, "while scanning a block scalar, found an indentation indicator equal to 0"));
                }
                increment = (self.at(0) - b'0') as usize;
                self.skip_non_blank();
            }
        } else if c.is_ascii_digit() {
            if c == b'0' {
                return Err(error(start, "while scanning a block scalar, found an indentation indicator equal to 0"));
            }
            increment = (c - b'0') as usize;
            self.skip_non_blank();
            let c = self.at(0);
            if c == b'+' || c == b'-' {
                chomp = if c == b'+' { Chomp::Keep } else { Chomp::Strip };
                self.skip_non_blank();
            }
        }
        self.skip_ws_to_eol(true)?;
        if !is_breakz(self.at(0)) {
            return Err(error(start, "while scanning a block scalar, did not find expected comment or line break"));
        }
        if is_break(self.at(0)) {
            self.skip_break();
            chomp_break.push('\n');
        }
        if self.at(0) == b'\t' {
            return Err(error(start, "a block scalar content cannot start with a tab"));
        }
        if increment > 0 {
            indent = if self.indent >= 0 { (self.indent + increment as isize) as usize } else { increment };
        }
        if indent == 0 {
            let mut max_indent = 0;
            loop {
                while self.at(0) == b' ' {
                    self.skip_blank();
                }
                if self.mark.col > max_indent {
                    max_indent = self.mark.col;
                }
                if is_break(self.at(0)) {
                    self.skip_break();
                    trailing_breaks.push('\n');
                } else {
                    break;
                }
            }
            indent = max_indent.max((self.indent + 1) as usize);
            if self.indent > 0 {
                indent = indent.max(1);
            }
        } else {
            self.skip_block_indent(indent, &mut trailing_breaks);
        }
        if self.at_z() {
            let contents = if chomp == Chomp::Strip || self.mark.line == start.line {
                String::new()
            } else if chomp == Chomp::Clip || trailing_breaks.is_empty() {
                chomp_break
            } else {
                trailing_breaks
            };
            return Ok(Token::new(start, Tok::Scalar(false, Text::Own(contents))));
        }
        if self.mark.col < indent && (self.mark.col as isize) > self.indent {
            return Err(error(self.mark, "wrongly indented line in block scalar"));
        }
        let start = self.mark;
        while self.mark.col == indent && !self.at_z() {
            // saphyr misses `---` here, so a top-level block scalar ran on into the next document.
            if indent == 0 && self.is_doc_indicator() {
                break;
            }
            let trailing_blank = is_blank(self.at(0));
            if !literal && !leading_break.is_empty() && !leading_blank && !trailing_blank {
                s.push_str(&trailing_breaks);
                if trailing_breaks.is_empty() {
                    s.push(' ');
                }
            } else {
                s.push_str(&leading_break);
                s.push_str(&trailing_breaks);
            }
            leading_break.clear();
            trailing_breaks.clear();
            leading_blank = is_blank(self.at(0));
            let line = self.pos;
            self.skip_to_eol();
            s.push_str(&self.text()[line..self.pos]);
            if self.at_z() {
                break;
            }
            self.skip_break();
            leading_break.push('\n');
            self.skip_block_indent(indent, &mut trailing_breaks);
        }
        if chomp != Chomp::Strip {
            s.push_str(&leading_break);
            if self.at_z() && self.mark.col >= indent.max(1) {
                s.push('\n');
            }
        }
        if chomp == Chomp::Keep {
            s.push_str(&trailing_breaks);
        }
        Ok(Token::new(start, Tok::Scalar(false, Text::Own(s))))
    }

    fn skip_block_indent(&mut self, indent: usize, breaks: &mut String) {
        loop {
            while self.mark.col < indent && self.at(0) == b' ' {
                self.skip_blank();
            }
            if is_break(self.at(0)) {
                self.skip_break();
                breaks.push('\n');
            } else {
                break;
            }
        }
    }

    fn fetch_flow_scalar(&mut self, single: bool) -> Result<(), String> {
        self.save_simple_key();
        self.key_allowed = false;
        let t = self.scan_flow_scalar(single)?;
        self.skip_to_next_token()?;
        self.adjacent_value_at = self.mark.index;
        self.tokens.push_back(t);
        Ok(())
    }

    /// The end of a quoted scalar that needs no unescaping or folding, when it starts here.
    fn simple_quoted_end(&self, single: bool) -> Option<usize> {
        let q = if single { b'\'' } else { b'"' };
        let mut i = self.pos + 1;
        while i < self.bytes().len() {
            let c = self.bytes()[i];
            if c == q {
                if single && self.bytes().get(i + 1) == Some(&b'\'') {
                    return None;
                }
                return Some(i);
            }
            if c == b'\n' || c == b'\r' || c == 0 || (!single && c == b'\\') {
                return None;
            }
            i += 1;
        }
        None
    }

    fn scan_flow_scalar(&mut self, single: bool) -> Result<Token, String> {
        let start = self.mark;
        if (self.mark.col as isize + 1) >= self.indent {
            if let Some(end) = self.simple_quoted_end(single) {
                let text = Text::Span(self.pos + 1, end);
                let n = count_chars(&self.bytes()[self.pos + 1..end]) + 2;
                self.pos = end + 1;
                self.mark.index += n;
                self.mark.col += n;
                self.leading_ws = false;
                self.check_after_quoted(start)?;
                return Ok(Token::new(start, Tok::Scalar(false, text)));
            }
        }
        let mut s = String::new();
        let mut leading_break = String::new();
        let mut trailing_breaks = String::new();
        let mut whitespaces = String::new();
        self.skip_non_blank();
        loop {
            if self.mark.col == 0 && self.is_doc_indicator() {
                return Err(error(start, "while scanning a quoted scalar, found unexpected document indicator"));
            }
            if self.at_z() {
                return Err(error(start, "while scanning a quoted scalar, found unexpected end of stream"));
            }
            if (self.mark.col as isize) < self.indent {
                return Err(error(start, "invalid indentation in quoted scalar"));
            }
            let mut leading_blanks = false;
            while !is_blankz(self.at(0)) {
                let c = self.at(0);
                if c == b'\'' && single {
                    if self.at(1) == b'\'' {
                        s.push('\'');
                        self.skip_n_non_blank(2);
                        continue;
                    }
                    break;
                } else if c == b'"' && !single {
                    break;
                } else if c == b'\\' && !single && is_break(self.at(1)) {
                    self.skip_non_blank();
                    self.skip_linebreak();
                    leading_blanks = true;
                    break;
                } else if c == b'\\' && !single {
                    let e = self.escape(start)?;
                    s.push(e);
                } else {
                    s.push(self.peek_char());
                    self.skip_non_blank();
                }
            }
            let c = self.at(0);
            if (c == b'\'' && single) || (c == b'"' && !single) {
                break;
            }
            while is_blank(self.at(0)) || is_break(self.at(0)) {
                if is_blank(self.at(0)) {
                    if leading_blanks {
                        if self.at(0) == b'\t' && (self.mark.col as isize) < self.indent {
                            return Err(error(self.mark, "tab cannot be used as indentation"));
                        }
                    } else {
                        whitespaces.push(self.at(0) as char);
                    }
                    self.skip_blank();
                } else if leading_blanks {
                    self.skip_break();
                    trailing_breaks.push('\n');
                } else {
                    whitespaces.clear();
                    self.skip_break();
                    leading_break.push('\n');
                    leading_blanks = true;
                }
            }
            if leading_blanks {
                if leading_break.is_empty() {
                    s.push_str(&trailing_breaks);
                    trailing_breaks.clear();
                } else {
                    if trailing_breaks.is_empty() {
                        s.push(' ');
                    } else {
                        s.push_str(&trailing_breaks);
                        trailing_breaks.clear();
                    }
                    leading_break.clear();
                }
            } else {
                s.push_str(&whitespaces);
                whitespaces.clear();
            }
        }
        self.skip_non_blank();
        self.check_after_quoted(start)?;
        Ok(Token::new(start, Tok::Scalar(false, Text::Own(s))))
    }

    fn check_after_quoted(&mut self, start: Mark) -> Result<(), String> {
        self.skip_ws_to_eol(true)?;
        let ok = match self.at(0) {
            b',' | b'}' | b']' => self.flow_level > 0,
            b':' => self.flow_level > 0 || start.line == self.mark.line,
            c => is_breakz(c),
        };
        if !ok {
            return Err(error(self.mark, "invalid trailing content after double-quoted scalar"));
        }
        Ok(())
    }

    fn escape(&mut self, start: Mark) -> Result<char, String> {
        let mut len = 0;
        let c = match self.at(1) {
            b'0' => '\0',
            b'a' => '\x07',
            b'b' => '\x08',
            b't' | b'\t' => '\t',
            b'n' => '\n',
            b'v' => '\x0b',
            b'f' => '\x0c',
            b'r' => '\r',
            b'e' => '\x1b',
            b' ' => ' ',
            b'"' => '"',
            b'/' => '/',
            b'\\' => '\\',
            b'N' => '\u{85}',
            b'_' => '\u{a0}',
            b'L' => '\u{2028}',
            b'P' => '\u{2029}',
            b'x' => {
                len = 2;
                '\0'
            }
            b'u' => {
                len = 4;
                '\0'
            }
            b'U' => {
                len = 8;
                '\0'
            }
            _ => return Err(error(start, "while parsing a quoted scalar, found unknown escape character")),
        };
        self.skip_n_non_blank(2);
        if len == 0 {
            return Ok(c);
        }
        let mut v = 0u32;
        for i in 0..len {
            let h = self.at(i);
            if !is_hex(h) {
                return Err(error(start, "while parsing a quoted scalar, did not find expected hexadecimal number"));
            }
            v = (v << 4) + hex(h);
        }
        match char::from_u32(v) {
            Some(c) => {
                self.skip_n_non_blank(len);
                Ok(c)
            }
            None => Err(error(start, "while parsing a quoted scalar, found invalid Unicode character escape code")),
        }
    }

    fn fetch_plain_scalar(&mut self) -> Result<(), String> {
        self.save_simple_key();
        self.key_allowed = false;
        let t = self.scan_plain_scalar()?;
        self.tokens.push_back(t);
        Ok(())
    }

    fn scan_plain_scalar(&mut self) -> Result<Token, String> {
        self.unroll_non_block_indents();
        let indent = self.indent + 1;
        let start = self.mark;
        let in_flow = self.flow_level > 0;
        if in_flow && (start.col as isize) < indent {
            return Err(error(start, "invalid indentation in flow construct"));
        }
        // The text stays a slice of the input until a line break folds into it.
        let first = self.pos;
        let mut last = self.pos;
        let mut owned: Option<String> = None;
        let mut whitespaces = String::new();
        let mut leading_break = false;
        let mut trailing_breaks = 0usize;
        let mut empty = true;
        loop {
            if (self.leading_ws && self.is_doc_indicator()) || self.at(0) == b'#' {
                break;
            }
            if in_flow && self.at(0) == b'-' && is_flow(self.at(1)) {
                return Err(error(self.mark, "plain scalar cannot start with '-' followed by ,[]{}"));
            }
            if !is_blankz(self.at(0)) && self.can_be_plain(in_flow) {
                if self.leading_ws {
                    if leading_break {
                        let s = owned.get_or_insert_with(|| self.text()[first..last].to_string());
                        if trailing_breaks == 0 {
                            s.push(' ');
                        } else {
                            for _ in 0..trailing_breaks {
                                s.push('\n');
                            }
                        }
                        trailing_breaks = 0;
                        leading_break = false;
                    } else if trailing_breaks > 0 {
                        let s = owned.get_or_insert_with(|| self.text()[first..last].to_string());
                        for _ in 0..trailing_breaks {
                            s.push('\n');
                        }
                        trailing_breaks = 0;
                    }
                    self.leading_ws = false;
                } else if !whitespaces.is_empty() {
                    if let Some(s) = &mut owned {
                        s.push_str(&whitespaces);
                    }
                    whitespaces.clear();
                }
                let seg = self.pos;
                self.pos += char_len(self.bytes()[self.pos]);
                while !is_blankz(self.at(0)) && self.can_be_plain(in_flow) {
                    self.pos += char_len(self.bytes()[self.pos]);
                }
                let n = count_chars(&self.bytes()[seg..self.pos]);
                self.mark.index += n;
                self.mark.col += n;
                self.leading_ws = false;
                if let Some(s) = &mut owned {
                    s.push_str(&self.text()[seg..self.pos]);
                }
                empty = false;
                last = self.pos;
            }
            if !(is_blank(self.at(0)) || is_break(self.at(0))) {
                break;
            }
            while is_blank(self.at(0)) || is_break(self.at(0)) {
                if is_blank(self.at(0)) {
                    if !self.leading_ws {
                        whitespaces.push(self.at(0) as char);
                        self.skip_blank();
                    } else if (self.mark.col as isize) < indent && self.at(0) == b'\t' {
                        self.skip_ws_to_eol(true)?;
                        if !is_breakz(self.at(0)) {
                            return Err(error(start, "while scanning a plain scalar, found a tab"));
                        }
                    } else {
                        self.skip_blank();
                    }
                } else if self.leading_ws {
                    self.skip_break();
                    trailing_breaks += 1;
                } else {
                    whitespaces.clear();
                    self.skip_break();
                    leading_break = true;
                    self.leading_ws = true;
                }
            }
            if !in_flow && (self.mark.col as isize) < indent {
                break;
            }
        }
        if self.leading_ws {
            self.key_allowed = true;
        }
        if empty {
            return Err(error(start, "unexpected end of plain scalar"));
        }
        let text = match owned {
            Some(s) => Text::Own(s),
            None => Text::Span(first, last),
        };
        Ok(Token::new(start, Tok::Scalar(true, text)))
    }

    fn fetch_key(&mut self) -> Result<(), String> {
        let start = self.mark;
        if self.flow_level == 0 {
            if !self.key_allowed {
                return Err(error(self.mark, "mapping keys are not allowed in this context"));
            }
            self.roll_indent(start.col, None, Tok::BlockMapStart, start);
        } else {
            self.flow_map_started = true;
        }
        self.remove_simple_key()?;
        self.key_allowed = self.flow_level == 0;
        self.skip_non_blank();
        self.skip_yaml_whitespace()?;
        if self.at(0) == b'\t' {
            return Err(error(self.mark, "tabs disallowed in this context"));
        }
        self.push(start, Tok::Key);
        Ok(())
    }

    fn fetch_flow_value(&mut self) -> Result<(), String> {
        let nc = self.at(1);
        if self.mark.index != self.adjacent_value_at && (nc == b'[' || nc == b'{') {
            return Err(error(self.mark, "':' may not precede any of `[{` in flow mapping"));
        }
        self.fetch_value()
    }

    fn fetch_value(&mut self) -> Result<(), String> {
        let sk = match self.keys.last() {
            Some(k) => *k,
            None => SimpleKey::none(),
        };
        let start = self.mark;
        let implicit_map = !self.implicit.is_empty() && !self.flow_map_started;
        if implicit_map {
            if let Some(s) = self.implicit.last_mut() {
                *s = true;
            }
        }
        self.skip_non_blank();
        if self.at(0) == b'\t' {
            let (_, ws) = self.skip_ws_to_eol(true)?;
            if !ws && (self.at(0) == b'-' || is_alpha(self.at(0))) {
                return Err(error(self.mark, "':' must be followed by a valid YAML whitespace"));
            }
        }
        if sk.possible {
            self.insert_at(sk.token_number, Token::new(sk.mark, Tok::Key));
            if implicit_map {
                if sk.mark.line < start.line {
                    return Err(error(start, "illegal placement of ':' indicator"));
                }
                self.insert_at(sk.token_number, Token::new(sk.mark, Tok::FlowMapStart));
            }
            self.roll_indent(sk.mark.col, Some(sk.token_number), Tok::BlockMapStart, sk.mark);
            self.roll_one_col_indent();
            if let Some(k) = self.keys.last_mut() {
                k.possible = false;
            }
            self.key_allowed = false;
        } else {
            if implicit_map {
                self.push(start, Tok::FlowMapStart);
            }
            if self.flow_level == 0 {
                if !self.key_allowed {
                    return Err(error(start, "mapping values are not allowed in this context"));
                }
                self.roll_indent(start.col, None, Tok::BlockMapStart, start);
            }
            self.roll_one_col_indent();
            self.key_allowed = self.flow_level == 0;
        }
        self.push(start, Tok::Value);
        Ok(())
    }

    fn roll_indent(&mut self, col: usize, number: Option<usize>, tok: Tok, mark: Mark) {
        if self.flow_level > 0 {
            return;
        }
        if self.indent <= col as isize {
            if let Some(last) = self.indents.last() {
                if !last.needs_block_end {
                    self.indent = last.indent;
                    self.indents.pop();
                }
            }
        }
        if self.indent < col as isize {
            self.indents.push(Indent { indent: self.indent, needs_block_end: true });
            self.indent = col as isize;
            let t = Token::new(mark, tok);
            match number {
                Some(n) => self.insert_at(n, t),
                None => self.tokens.push_back(t),
            }
        }
    }

    fn unroll_indent(&mut self, col: isize) {
        if self.flow_level > 0 {
            return;
        }
        while self.indent > col {
            let last = match self.indents.pop() {
                Some(i) => i,
                None => break,
            };
            self.indent = last.indent;
            if last.needs_block_end {
                self.push(self.mark, Tok::BlockEnd);
            }
        }
    }

    fn roll_one_col_indent(&mut self) {
        if self.flow_level == 0 && self.indents.last().is_some_and(|i| i.needs_block_end) {
            self.indents.push(Indent { indent: self.indent, needs_block_end: false });
            self.indent += 1;
        }
    }

    fn unroll_non_block_indents(&mut self) {
        while let Some(last) = self.indents.last() {
            if last.needs_block_end {
                break;
            }
            self.indent = last.indent;
            self.indents.pop();
        }
    }

    fn save_simple_key(&mut self) {
        if self.key_allowed {
            let required = self.flow_level == 0
                && self.indent == self.mark.col as isize
                && self.indents.last().is_some_and(|i| i.needs_block_end);
            let sk = SimpleKey { possible: true, required, token_number: self.parsed + self.tokens.len(), mark: self.mark };
            self.keys.pop();
            self.keys.push(sk);
        }
    }

    fn remove_simple_key(&mut self) -> Result<(), String> {
        if let Some(last) = self.keys.last_mut() {
            if last.possible && last.required {
                return Err(error(self.mark, "simple key expected"));
            }
            last.possible = false;
        }
        Ok(())
    }

    fn end_implicit_mapping(&mut self, mark: Mark) {
        if let Some(inside) = self.implicit.last_mut() {
            if *inside {
                *inside = false;
                self.flow_map_started = false;
                self.push(mark, Tok::FlowMapEnd);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    StreamStart,
    ImplicitDocStart,
    DocStart,
    DocContent,
    DocEnd,
    BlockNode,
    BlockSeqFirst,
    BlockSeqEntry,
    IndentlessEntry,
    BlockMapFirst,
    BlockMapKey,
    BlockMapValue,
    FlowSeqFirst,
    FlowSeqEntry,
    FlowSeqMapKey,
    FlowSeqMapValue,
    FlowSeqMapEnd,
    FlowMapFirst,
    FlowMapKey,
    FlowMapValue,
    FlowMapEmptyValue,
    End,
}

/// A token's kind without its data.
#[derive(Clone, Copy, PartialEq)]
enum K {
    StreamStart,
    StreamEnd,
    Version,
    TagDirective,
    DocStart,
    DocEnd,
    BlockSeqStart,
    BlockMapStart,
    BlockEnd,
    FlowSeqStart,
    FlowSeqEnd,
    FlowMapStart,
    FlowMapEnd,
    BlockEntry,
    FlowEntry,
    Key,
    Value,
    Alias,
    Anchor,
    Tag,
    Scalar,
}

fn kind(t: &Tok) -> K {
    match t {
        Tok::StreamStart => K::StreamStart,
        Tok::StreamEnd => K::StreamEnd,
        Tok::Version => K::Version,
        Tok::TagDirective(..) => K::TagDirective,
        Tok::DocStart => K::DocStart,
        Tok::DocEnd => K::DocEnd,
        Tok::BlockSeqStart => K::BlockSeqStart,
        Tok::BlockMapStart => K::BlockMapStart,
        Tok::BlockEnd => K::BlockEnd,
        Tok::FlowSeqStart => K::FlowSeqStart,
        Tok::FlowSeqEnd => K::FlowSeqEnd,
        Tok::FlowMapStart => K::FlowMapStart,
        Tok::FlowMapEnd => K::FlowMapEnd,
        Tok::BlockEntry => K::BlockEntry,
        Tok::FlowEntry => K::FlowEntry,
        Tok::Key => K::Key,
        Tok::Value => K::Value,
        Tok::Alias(..) => K::Alias,
        Tok::Anchor(..) => K::Anchor,
        Tok::Tag(..) => K::Tag,
        Tok::Scalar(..) => K::Scalar,
    }
}

/// A resolved tag: whether it is in the YAML core schema (`!!`), and its suffix.
struct Tag {
    core: bool,
    suffix: String,
}

const CORE: &str = "tag:yaml.org,2002:";

enum Event {
    StreamStart,
    StreamEnd,
    DocStart,
    DocEnd,
    Alias(usize),
    /// Whether it is plain, the text, its anchor id (0 for none) and its tag.
    Scalar(bool, Text, usize, Option<Tag>),
    SeqStart(usize),
    SeqEnd,
    MapStart(usize),
    MapEnd,
}

fn empty_scalar() -> Event {
    Event::Scalar(true, Text::Static("~"), 0, None)
}

/// An open collection: its items, its anchor id and where it starts.
enum Frame {
    Seq(Vec<Value>, usize, Mark),
    Map(Map, Option<Rc<String>>, usize, Mark),
}

struct Parser<S> {
    sc: Scanner<S>,
    states: Vec<State>,
    state: State,
    token: Option<Token>,
    anchors: HashMap<String, usize>,
    anchor_count: usize,
    tags: Vec<(String, String)>,
    /// The value of each anchor id, once its node is complete.
    anchored: Vec<Option<Value>>,
    keys: Keys,
}

type Step = Result<(Event, Mark), String>;

impl<S> Parser<S> {
    fn with<T>(self, src: T) -> Parser<T> {
        Parser {
            sc: self.sc.with(src),
            states: self.states,
            state: self.state,
            token: self.token,
            anchors: self.anchors,
            anchor_count: self.anchor_count,
            tags: self.tags,
            anchored: self.anchored,
            keys: self.keys,
        }
    }
}

impl<S: Source> Parser<S> {
    fn new(text: S) -> Parser<S> {
        let mut sc = Scanner::new(text);
        // A byte order mark starts the stream, not the first key, though saphyr keeps it.
        if sc.text().starts_with('\u{feff}') {
            sc.pos = 3;
        }
        Parser {
            sc,
            states: Vec::new(),
            state: State::StreamStart,
            token: None,
            anchors: HashMap::new(),
            anchor_count: 1,
            tags: Vec::new(),
            anchored: Vec::new(),
            keys: Keys::new(),
        }
    }

    fn peek(&mut self) -> Result<(K, Mark), String> {
        if self.token.is_none() {
            self.token = Some(self.sc.next_token()?);
        }
        match &self.token {
            Some(t) => Ok((t.kind, t.mark)),
            None => Err(error(self.sc.mark, "unexpected eof")),
        }
    }

    fn take(&mut self) -> Result<Token, String> {
        self.peek()?;
        match self.token.take() {
            Some(t) => Ok(t),
            None => Err(error(self.sc.mark, "unexpected eof")),
        }
    }

    fn skip(&mut self) {
        self.token = None;
    }

    fn pop_state(&mut self) {
        self.state = self.states.pop().unwrap_or(State::End);
    }

    fn event(&mut self) -> Step {
        match self.state {
            State::End => Ok((Event::StreamEnd, self.sc.mark)),
            State::StreamStart => {
                let (k, m) = self.peek()?;
                if k != K::StreamStart {
                    return Err(error(m, "did not find expected <stream-start>"));
                }
                self.state = State::ImplicitDocStart;
                self.skip();
                Ok((Event::StreamStart, m))
            }
            State::ImplicitDocStart => self.document_start(true),
            State::DocStart => self.document_start(false),
            State::DocContent => self.document_content(),
            State::DocEnd => self.document_end(),
            State::BlockNode => self.node(true, false),
            State::BlockMapFirst => self.block_mapping_key(true),
            State::BlockMapKey => self.block_mapping_key(false),
            State::BlockMapValue => self.block_mapping_value(),
            State::BlockSeqFirst => self.block_sequence_entry(true),
            State::BlockSeqEntry => self.block_sequence_entry(false),
            State::FlowSeqFirst => self.flow_sequence_entry(true),
            State::FlowSeqEntry => self.flow_sequence_entry(false),
            State::FlowMapFirst => self.flow_mapping_key(true),
            State::FlowMapKey => self.flow_mapping_key(false),
            State::FlowMapValue => self.flow_mapping_value(false),
            State::FlowMapEmptyValue => self.flow_mapping_value(true),
            State::IndentlessEntry => self.indentless_sequence_entry(),
            State::FlowSeqMapKey => self.flow_sequence_entry_mapping_key(),
            State::FlowSeqMapValue => self.flow_sequence_entry_mapping_value(),
            State::FlowSeqMapEnd => {
                self.state = State::FlowSeqEntry;
                Ok((Event::MapEnd, self.sc.mark))
            }
        }
    }

    fn document_start(&mut self, implicit: bool) -> Step {
        while self.peek()?.0 == K::DocEnd {
            self.skip();
        }
        let (k, m) = self.peek()?;
        match k {
            K::StreamEnd => {
                self.state = State::End;
                self.skip();
                Ok((Event::StreamEnd, m))
            }
            K::Version | K::TagDirective | K::DocStart => self.explicit_document_start(),
            _ if implicit => {
                self.directives()?;
                self.states.push(State::DocEnd);
                self.state = State::BlockNode;
                Ok((Event::DocStart, m))
            }
            _ => self.explicit_document_start(),
        }
    }

    // saphyr starts a new tag table at each directive, so only the last %TAG of a document counts.
    fn directives(&mut self) -> Result<(), String> {
        let mut version = false;
        loop {
            let (k, m) = self.peek()?;
            let mut tags = Vec::new();
            match k {
                K::Version => {
                    if version {
                        return Err(error(m, "duplicate version directive"));
                    }
                    version = true;
                }
                K::TagDirective => {
                    if let Tok::TagDirective(hp) = self.take()?.tok {
                        tags.push(*hp);
                    }
                }
                _ => break,
            }
            self.tags = tags;
            self.skip();
        }
        Ok(())
    }

    fn explicit_document_start(&mut self) -> Step {
        self.directives()?;
        let (k, m) = self.peek()?;
        if k != K::DocStart {
            return Err(error(m, "did not find expected <document start>"));
        }
        self.states.push(State::DocEnd);
        self.state = State::DocContent;
        self.skip();
        Ok((Event::DocStart, m))
    }

    fn document_content(&mut self) -> Step {
        let (k, m) = self.peek()?;
        match k {
            K::Version | K::TagDirective | K::DocStart | K::DocEnd | K::StreamEnd => {
                self.pop_state();
                Ok((empty_scalar(), m))
            }
            _ => self.node(true, false),
        }
    }

    fn document_end(&mut self) -> Step {
        let (k, m) = self.peek()?;
        let explicit = k == K::DocEnd;
        if explicit {
            self.skip();
        }
        self.tags.clear();
        if explicit {
            self.state = State::ImplicitDocStart;
        } else {
            let (k, m2) = self.peek()?;
            if k == K::Version || k == K::TagDirective {
                return Err(error(m2, "missing explicit document end marker before directive"));
            }
            self.state = State::DocStart;
        }
        Ok((Event::DocEnd, m))
    }

    fn register_anchor(&mut self, a: usize, b: usize) -> usize {
        let id = self.anchor_count;
        self.anchor_count += 1;
        let name = self.sc.text()[a..b].to_string();
        self.anchors.insert(name, id);
        id
    }

    fn node(&mut self, block: bool, indentless: bool) -> Step {
        let mut anchor = 0;
        let mut tag = None;
        let (k, _) = self.peek()?;
        match k {
            K::Alias => {
                self.pop_state();
                let t = self.take()?;
                if let Tok::Alias(a, b) = t.tok {
                    if let Some(id) = self.anchors.get(&self.sc.text()[a..b]) {
                        return Ok((Event::Alias(*id), t.mark));
                    }
                }
                return Err(error(t.mark, "while parsing node, found unknown anchor"));
            }
            K::Anchor => {
                let t = self.take()?;
                if let Tok::Anchor(a, b) = t.tok {
                    anchor = self.register_anchor(a, b);
                }
                if self.peek()?.0 == K::Tag {
                    if let Tok::Tag(hs) = self.take()?.tok {
                        let (handle, suffix) = *hs;
                        tag = Some(self.resolve_tag(t.mark, &handle, suffix)?);
                    }
                }
            }
            K::Tag => {
                let t = self.take()?;
                if let Tok::Tag(hs) = t.tok {
                    let (handle, suffix) = *hs;
                    tag = Some(self.resolve_tag(t.mark, &handle, suffix)?);
                }
                if self.peek()?.0 == K::Anchor {
                    if let Tok::Anchor(a, b) = self.take()?.tok {
                        anchor = self.register_anchor(a, b);
                    }
                }
            }
            _ => {}
        }
        let (k, m) = self.peek()?;
        match k {
            K::BlockEntry if indentless => {
                self.state = State::IndentlessEntry;
                Ok((Event::SeqStart(anchor), m))
            }
            K::Scalar => {
                self.pop_state();
                match self.take()?.tok {
                    Tok::Scalar(plain, s) => Ok((Event::Scalar(plain, s, anchor, tag), m)),
                    _ => Err(error(m, "unexpected token")),
                }
            }
            K::FlowSeqStart => {
                self.state = State::FlowSeqFirst;
                Ok((Event::SeqStart(anchor), m))
            }
            K::FlowMapStart => {
                self.state = State::FlowMapFirst;
                Ok((Event::MapStart(anchor), m))
            }
            K::BlockSeqStart if block => {
                self.state = State::BlockSeqFirst;
                Ok((Event::SeqStart(anchor), m))
            }
            K::BlockMapStart if block => {
                self.state = State::BlockMapFirst;
                Ok((Event::MapStart(anchor), m))
            }
            _ if tag.is_some() || anchor > 0 => {
                self.pop_state();
                Ok((Event::Scalar(true, Text::Static(""), anchor, tag), m))
            }
            _ => Err(error(m, "while parsing a node, did not find expected node content")),
        }
    }

    fn block_mapping_key(&mut self, first: bool) -> Step {
        if first {
            self.peek()?;
            self.skip();
        }
        let (k, m) = self.peek()?;
        match k {
            K::Key => {
                self.skip();
                let (k, m) = self.peek()?;
                if matches!(k, K::Key | K::Value | K::BlockEnd) {
                    self.state = State::BlockMapValue;
                    Ok((empty_scalar(), m))
                } else {
                    self.states.push(State::BlockMapValue);
                    self.node(true, true)
                }
            }
            K::Value => {
                self.state = State::BlockMapValue;
                Ok((empty_scalar(), m))
            }
            K::BlockEnd => {
                self.pop_state();
                self.skip();
                Ok((Event::MapEnd, m))
            }
            _ => Err(error(m, "while parsing a block mapping, did not find expected key")),
        }
    }

    fn block_mapping_value(&mut self) -> Step {
        let (k, m) = self.peek()?;
        if k == K::Value {
            self.skip();
            let (k, _) = self.peek()?;
            if matches!(k, K::Key | K::Value | K::BlockEnd) {
                self.state = State::BlockMapKey;
                return Ok((empty_scalar(), m));
            }
            self.states.push(State::BlockMapKey);
            return self.node(true, true);
        }
        self.state = State::BlockMapKey;
        Ok((empty_scalar(), m))
    }

    fn flow_mapping_key(&mut self, first: bool) -> Step {
        if first {
            self.peek()?;
            self.skip();
        }
        let (k, m) = self.peek()?;
        if k != K::FlowMapEnd {
            if !first {
                if k == K::FlowEntry {
                    self.skip();
                } else {
                    return Err(error(m, "while parsing a flow mapping, did not find expected ',' or '}'"));
                }
            }
            let (k, m2) = self.peek()?;
            match k {
                K::Key => {
                    self.skip();
                    let (k, m3) = self.peek()?;
                    if matches!(k, K::Value | K::FlowEntry | K::FlowMapEnd) {
                        self.state = State::FlowMapValue;
                        return Ok((empty_scalar(), m3));
                    }
                    self.states.push(State::FlowMapValue);
                    return self.node(false, false);
                }
                K::Value => {
                    self.state = State::FlowMapValue;
                    return Ok((empty_scalar(), m2));
                }
                K::FlowMapEnd => {}
                _ => {
                    self.states.push(State::FlowMapEmptyValue);
                    return self.node(false, false);
                }
            }
        }
        self.pop_state();
        self.skip();
        Ok((Event::MapEnd, m))
    }

    fn flow_mapping_value(&mut self, empty: bool) -> Step {
        let (k, m) = self.peek()?;
        if !empty && k == K::Value {
            self.skip();
            let (k, _) = self.peek()?;
            if !matches!(k, K::FlowEntry | K::FlowMapEnd) {
                self.states.push(State::FlowMapKey);
                return self.node(false, false);
            }
        }
        self.state = State::FlowMapKey;
        Ok((empty_scalar(), m))
    }

    fn flow_sequence_entry(&mut self, first: bool) -> Step {
        if first {
            self.peek()?;
            self.skip();
        }
        let (k, m) = self.peek()?;
        match k {
            K::FlowSeqEnd => {
                self.pop_state();
                self.skip();
                return Ok((Event::SeqEnd, m));
            }
            K::FlowEntry if !first => self.skip(),
            _ if !first => return Err(error(m, "while parsing a flow sequence, expected ',' or ']'")),
            _ => {}
        }
        let (k, m) = self.peek()?;
        match k {
            K::FlowSeqEnd => {
                self.pop_state();
                self.skip();
                Ok((Event::SeqEnd, m))
            }
            K::Key => {
                self.state = State::FlowSeqMapKey;
                self.skip();
                Ok((Event::MapStart(0), m))
            }
            _ => {
                self.states.push(State::FlowSeqEntry);
                self.node(false, false)
            }
        }
    }

    fn indentless_sequence_entry(&mut self) -> Step {
        let (k, m) = self.peek()?;
        if k != K::BlockEntry {
            self.pop_state();
            return Ok((Event::SeqEnd, m));
        }
        self.skip();
        let (k, _) = self.peek()?;
        if matches!(k, K::BlockEntry | K::Key | K::Value | K::BlockEnd) {
            self.state = State::IndentlessEntry;
            return Ok((empty_scalar(), m));
        }
        self.states.push(State::IndentlessEntry);
        self.node(true, false)
    }

    fn block_sequence_entry(&mut self, first: bool) -> Step {
        if first {
            self.peek()?;
            self.skip();
        }
        let (k, m) = self.peek()?;
        match k {
            K::BlockEnd => {
                self.pop_state();
                self.skip();
                Ok((Event::SeqEnd, m))
            }
            K::BlockEntry => {
                self.skip();
                let (k, _) = self.peek()?;
                if matches!(k, K::BlockEntry | K::BlockEnd) {
                    self.state = State::BlockSeqEntry;
                    return Ok((empty_scalar(), m));
                }
                self.states.push(State::BlockSeqEntry);
                self.node(true, false)
            }
            _ => Err(error(m, "while parsing a block collection, did not find expected '-' indicator")),
        }
    }

    fn flow_sequence_entry_mapping_key(&mut self) -> Step {
        let (k, m) = self.peek()?;
        if matches!(k, K::Value | K::FlowEntry | K::FlowSeqEnd) {
            self.skip();
            self.state = State::FlowSeqMapValue;
            return Ok((empty_scalar(), m));
        }
        self.states.push(State::FlowSeqMapValue);
        self.node(false, false)
    }

    fn flow_sequence_entry_mapping_value(&mut self) -> Step {
        let (k, m) = self.peek()?;
        if k == K::Value {
            self.skip();
            self.state = State::FlowSeqMapValue;
            let (k, m) = self.peek()?;
            if matches!(k, K::FlowEntry | K::FlowSeqEnd) {
                self.state = State::FlowSeqMapEnd;
                return Ok((empty_scalar(), m));
            }
            self.states.push(State::FlowSeqMapEnd);
            return self.node(false, false);
        }
        self.state = State::FlowSeqMapEnd;
        Ok((empty_scalar(), m))
    }

    fn resolve_tag(&self, mark: Mark, handle: &str, suffix: String) -> Result<Tag, String> {
        let get = |h: &str| self.tags.iter().find(|(k, _)| k == h).map(|(_, p)| p.clone());
        let prefix = if handle == "!!" {
            get("!!").unwrap_or_else(|| CORE.to_string())
        } else if handle.is_empty() && suffix == "!" {
            get("").unwrap_or_default()
        } else {
            match get(handle) {
                Some(p) => p,
                None => {
                    if handle.len() >= 2 && handle.starts_with('!') && handle.ends_with('!') {
                        return Err(error(mark, "the handle wasn't declared"));
                    }
                    handle.to_string()
                }
            }
        };
        Ok(Tag { core: prefix == CORE, suffix })
    }

    /// The next document's value, or None at the end of the stream.
    fn document(&mut self) -> Result<Option<Value>, String> {
        loop {
            match self.event()?.0 {
                Event::StreamStart => continue,
                Event::StreamEnd => return Ok(None),
                _ => break,
            }
        }
        let v = self.root()?;
        self.event()?;
        Ok(Some(v))
    }

    fn root(&mut self) -> Result<Value, String> {
        let mut stack: Vec<Frame> = Vec::new();
        loop {
            let (ev, mark) = self.event()?;
            let (v, anchor, at) = match ev {
                Event::Scalar(plain, s, anchor, tag) => {
                    let s = match s {
                        Text::Span(a, b) => Cow::Borrowed(&self.sc.text()[a..b]),
                        Text::Own(o) => Cow::Owned(o),
                        Text::Static(t) => Cow::Borrowed(t),
                    };
                    (scalar(plain, s, tag, mark)?, anchor, mark)
                }
                Event::SeqStart(a) => {
                    stack.push(Frame::Seq(Vec::new(), a, mark));
                    continue;
                }
                Event::MapStart(a) => {
                    stack.push(Frame::Map(Map::new(), None, a, mark));
                    continue;
                }
                Event::SeqEnd | Event::MapEnd => match stack.pop() {
                    Some(Frame::Seq(xs, a, at)) => (Value::arr(xs), a, at),
                    Some(Frame::Map(m, _, a, at)) => (Value::obj(m), a, at),
                    None => return Err(error(mark, "unexpected end of collection")),
                },
                Event::Alias(id) => match self.anchored.get(id - 1) {
                    Some(Some(v)) => (v.clone(), 0, mark),
                    _ => return Err(error(mark, "while parsing node, found unknown anchor")),
                },
                _ => return Err(error(mark, "unexpected event")),
            };
            if anchor > 0 {
                if self.anchored.len() < anchor {
                    self.anchored.resize(anchor, None);
                }
                self.anchored[anchor - 1] = Some(v.clone());
            }
            match stack.last_mut() {
                None => return Ok(v),
                Some(Frame::Seq(xs, ..)) => xs.push(v),
                Some(Frame::Map(m, key, ..)) => match key.take() {
                    None => *key = Some(self.keys.key(v, at)?),
                    Some(k) => m.insert(k, v),
                },
            }
        }
    }
}

/// Shares the `Rc` of short keys that repeat, as records in a list do.
struct Keys {
    slots: Vec<Option<Rc<String>>>,
}

impl Keys {
    fn new() -> Keys {
        Keys { slots: vec![None; 512] }
    }

    // rjq objects have only string keys: null, booleans and numbers become their JSON text, and
    // collections, whose text can grow without bound through aliases, are refused.
    fn key(&mut self, v: Value, at: Mark) -> Result<Rc<String>, String> {
        if let Value::Str(rc) = &v {
            return Ok(rc.clone());
        }
        let s = match v.as_str() {
            Some(s) => s,
            None => {
                return match v {
                    Value::Arr(_) | Value::Obj(_) => {
                        let what = if let Value::Arr(_) = v { "an array" } else { "an object" };
                        Err(format!("object keys must be strings, not {} ({}:{})", what, at.line, at.col))
                    }
                    Value::Bytes(b) => Ok(Rc::new(json::utf8_lossy(b.to_vec()))),
                    _ => Ok(Rc::new(json::to_json(&v))),
                };
            }
        };
        let mut h: u32 = 2166136261;
        for c in s.as_bytes() {
            h = (h ^ *c as u32).wrapping_mul(16777619);
        }
        let slot = (h as usize) & 511;
        if let Some(k) = &self.slots[slot] {
            if k.as_str() == s {
                return Ok(k.clone());
            }
        }
        let k = Rc::new(s.to_string());
        self.slots[slot] = Some(k.clone());
        Ok(k)
    }
}

fn tag_error(s: &str, known: bool, suffix: &str, mark: Mark) -> String {
    let msg = if known { "is incompatible with" } else { "encountered with unknown" };
    format!("scalar \"{}\" {} tag {} ({}:{})", s, msg, suffix, mark.line, mark.col)
}

fn scalar(plain: bool, s: Cow<str>, tag: Option<Tag>, mark: Mark) -> Result<Value, String> {
    let tag = match &tag {
        Some(t) if t.core => Some(t.suffix.as_str()),
        _ => None,
    };
    if !plain {
        return match tag {
            None | Some("str") => Ok(string_value(s)),
            Some("binary") => plain_scalar(s, tag, mark),
            Some(t) => Err(tag_error(&s, false, t, mark)),
        };
    }
    plain_scalar(s, tag, mark)
}

fn string_value(s: Cow<str>) -> Value {
    match s {
        Cow::Borrowed(b) => Value::str(b),
        Cow::Owned(o) => Value::string(o),
    }
}

fn plain_scalar(s: Cow<str>, tag: Option<&str>, mark: Mark) -> Result<Value, String> {
    let t = &*s;
    if tag.is_none() {
        let first = t.as_bytes().first().copied().unwrap_or(b' ');
        if !(first.is_ascii_digit() || matches!(first, b'-' | b'+' | b'.' | b'n' | b'N' | b't' | b'T' | b'f' | b'F' | b'~')) {
            return Ok(string_value(s));
        }
        // Plain decimals read the same as YAML and as JSON, except `-0`, which YAML reads as an int.
        if let Some(d) = num::scan_dec(t.as_bytes()) {
            if t != "-0" {
                return Ok(Value::fresh_dec(d));
            }
        }
    }
    let v = match (t, tag) {
        ("null" | "Null" | "NULL" | "~", None | Some("null")) => Value::Null,
        ("true" | "True" | "TRUE", None | Some("bool")) => Value::True,
        ("false" | "False" | "FALSE", None | Some("bool")) => Value::False,
        (_, Some(k @ ("null" | "bool"))) => return Err(tag_error(t, true, k, mark)),
        (".nan" | ".NaN" | ".NAN", None | Some("float")) => Value::Num(f64::NAN),
        (_, Some("int")) => match int_value(t) {
            Some(v) => v,
            None => return Err(tag_error(t, true, "int", mark)),
        },
        (_, Some("float")) => match float_value(t) {
            Some(v) => v,
            None => return Err(tag_error(t, true, "float", mark)),
        },
        (_, Some("str")) => string_value(s),
        (_, Some("binary")) => match base64(t) {
            Some(b) => Value::bytes(b),
            None => return Err(tag_error(t, true, "binary", mark)),
        },
        (_, None) => match int_value(t) {
            Some(v) => v,
            None => match float_value(t) {
                Some(v) => v,
                None => string_value(s),
            },
        },
        (_, Some(k)) => return Err(tag_error(t, false, k, mark)),
    };
    Ok(v)
}

/// The number for JSON number text, kept as jq keeps a parsed literal.
fn number(text: &str) -> Option<Value> {
    let t = text.as_bytes();
    match num::scan_dec(t) {
        Some(d) => Some(Value::fresh_dec(d)),
        None => num::scan_number(t, true).map(json::token_value),
    }
}

fn split_sign(s: &str) -> (bool, &str) {
    match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    }
}

// As jaq: `0x`, `0o` and `0b` prefixes, then Rust's integer parsing, which takes one more sign.
fn int_value(s: &str) -> Option<Value> {
    let (neg, s) = split_sign(s);
    let b = s.as_bytes();
    let (radix, digits) = match b.first() {
        Some(b'0') => match b.get(1) {
            Some(b'x') => (16, &s[2..]),
            Some(b'b') => (2, &s[2..]),
            Some(b'o') => (8, &s[2..]),
            Some(_) => return None,
            None => (2, s),
        },
        Some(b'1'..=b'9') => (10, s),
        _ => return None,
    };
    let (inner_neg, digits) = split_sign(digits);
    if digits.is_empty() {
        return None;
    }
    let mut dec: Vec<u8> = Vec::with_capacity(digits.len() + 2);
    for c in digits.bytes() {
        let d = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'z' => c - b'a' + 10,
            b'A'..=b'Z' => c - b'A' + 10,
            _ => return None,
        } as u32;
        if d >= radix {
            return None;
        }
        if radix == 10 {
            dec.push(d as u8);
            continue;
        }
        let mut carry = d;
        for x in dec.iter_mut().rev() {
            let y = *x as u32 * radix + carry;
            *x = (y % 10) as u8;
            carry = y / 10;
        }
        while carry > 0 {
            dec.insert(0, (carry % 10) as u8);
            carry /= 10;
        }
    }
    let start = dec.iter().position(|d| *d != 0).unwrap_or(dec.len());
    let mut text = String::with_capacity(dec.len() + 1);
    if start == dec.len() {
        text.push('0');
    } else {
        if neg != inner_neg {
            text.push('-');
        }
        for d in &dec[start..] {
            text.push((b'0' + d) as char);
        }
    }
    number(&text)
}

fn digit_run(s: &str) -> (&str, &str) {
    let n = s.bytes().take_while(|c| c.is_ascii_digit()).count();
    (&s[..n], &s[n..])
}

// YAML floats such as `1.`, `.5` and `+1e3`, written out as JSON numbers.
fn float_value(s: &str) -> Option<Value> {
    let (neg, rest) = split_sign(s);
    if matches!(rest, ".inf" | ".Inf" | ".INF") {
        return Some(Value::Num(if neg { f64::NEG_INFINITY } else { f64::INFINITY }));
    }
    let (i, r) = digit_run(rest);
    if i.starts_with('0') && i != "0" {
        return None;
    }
    let (dot, f, r) = match r.strip_prefix('.') {
        Some(r) => {
            let (f, r) = digit_run(r);
            (true, f, r)
        }
        None => (false, "", r),
    };
    if i.is_empty() && f.is_empty() {
        return None;
    }
    let (exp, e_neg, e, r) = match r.strip_prefix(['e', 'E']) {
        Some(r) => {
            let (en, r) = split_sign(r);
            let (e, r) = digit_run(r);
            (true, en, e, r)
        }
        None => (false, false, "", r),
    };
    if (exp && e.is_empty()) || !r.is_empty() {
        return None;
    }
    let mut text = String::with_capacity(s.len() + 2);
    if neg {
        text.push('-');
    }
    text.push_str(if i.is_empty() { "0" } else { i });
    if dot {
        text.push('.');
        text.push_str(if f.is_empty() { "0" } else { f });
    }
    if exp {
        text.push('e');
        if e_neg {
            text.push('-');
        }
        text.push_str(e);
    }
    number(&text)
}

/// Standard padded base64, after dropping white space, as `!!binary` holds.
fn base64(s: &str) -> Option<Vec<u8>> {
    let mut b: Vec<u8> = Vec::with_capacity(s.len());
    for c in s.chars() {
        if !c.is_whitespace() {
            if !c.is_ascii() {
                return None;
            }
            b.push(c as u8);
        }
    }
    if b.len() % 4 != 0 {
        return None;
    }
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    let quads = b.len() / 4;
    for q in 0..quads {
        let c = &b[q * 4..q * 4 + 4];
        let pad = if c[3] == b'=' { if c[2] == b'=' { 2 } else { 1 } } else { 0 };
        if pad > 0 && q + 1 != quads {
            return None;
        }
        let mut n = 0u32;
        for (j, &x) in c.iter().enumerate() {
            let d = if j >= 4 - pad { 0 } else { val(x)? };
            n = (n << 6) | d;
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        if (pad == 1 && bytes[2] != 0) || (pad == 2 && bytes[1] != 0) {
            return None;
        }
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

/// Appends `v` as a YAML document body (no `---` or `...`) to `out`, indented by two spaces.
pub fn write(v: &Value, out: &mut String) -> Result<(), String> {
    write_with(v, &Layout { indent: Some("  "), sort_keys: false, colors: None }, out);
    Ok(())
}

/// `toyaml`: `v` in flow style on one line, with keys unsorted and no color, whatever the flags.
pub fn to_flow(v: &Value) -> String {
    let mut s = String::new();
    write_with(v, &Layout { indent: None, sort_keys: false, colors: None }, &mut s);
    s
}

/// The error `fromyaml` raises when `input`, a string, isn't YAML; `e` is the reader's message.
pub fn from_error(input: &Value, e: &str) -> String {
    format!("cannot parse {} as YAML: {}", json::to_json(input), e)
}

/// jaq's output options for YAML.
pub struct Layout<'o> {
    /// The indent per level, or None for `--compact-output`, which writes flow style.
    pub indent: Option<&'o str>,
    pub sort_keys: bool,
    /// Escape sequences for null, false, true, numbers, strings, arrays, objects and keys.
    pub colors: Option<&'o [String; 8]>,
}

/// jaq's default colors.
pub fn default_colors() -> [String; 8] {
    colors_from("90:39:39:39:32:1;39:1;39:1;34", None)
}

/// Colors from a `JQ_COLORS` value, as jaq reads it: each field replaces one, and an empty field means none.
pub fn colors_from(spec: &str, base: Option<[String; 8]>) -> [String; 8] {
    let mut c = base.unwrap_or_default();
    for (i, f) in spec.split(':').take(8).enumerate() {
        c[i] = if f.is_empty() { String::new() } else { format!("\x1b[{}m", f) };
    }
    c
}

/// `write` with a layout.
pub fn write_with(v: &Value, layout: &Layout, out: &mut String) {
    let mut w = Writer { out, sink: None, failed: None, layout };
    w.value(v, 0);
}

/// `write_with`, writing `out` through to `sink` whenever it grows past a block.
pub fn write_to(v: &Value, layout: &Layout, out: &mut String, sink: &mut dyn std::io::Write) -> std::io::Result<()> {
    let mut w = Writer { out, sink: Some(sink), failed: None, layout };
    w.value(v, 0);
    match w.failed {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

const BLOCK: usize = 1 << 16;
const NULL: usize = 0;
const NUM: usize = 3;
const STR: usize = 4;
const ARR: usize = 5;
const OBJ: usize = 6;
const KEY: usize = 7;

struct Writer<'w, 'o> {
    out: &'w mut String,
    sink: Option<&'w mut dyn std::io::Write>,
    failed: Option<std::io::Error>,
    layout: &'w Layout<'o>,
}

fn is_nonempty_container(v: &Value) -> bool {
    match v {
        Value::Arr(a) => !a.is_empty(),
        Value::Obj(o) => o.len() > 0,
        _ => false,
    }
}

impl Writer<'_, '_> {
    fn spill(&mut self) {
        if self.out.len() < BLOCK || self.failed.is_some() {
            return;
        }
        if let Some(s) = &mut self.sink {
            if let Err(e) = s.write_all(self.out.as_bytes()) {
                self.failed = Some(e);
            }
            self.out.clear();
        }
    }

    fn color(&self, kind: usize) -> &str {
        match self.layout.colors {
            Some(c) => &c[kind],
            None => "",
        }
    }

    /// Writes `text` in the color for `kind`.
    fn styled(&mut self, kind: usize, text: &str) {
        let c = self.color(kind).to_string();
        self.out.push_str(&c);
        self.out.push_str(text);
        if !c.is_empty() {
            self.out.push_str("\x1b[0m");
        }
    }

    fn string(&mut self, kind: usize, s: &str) {
        let c = self.color(kind).to_string();
        self.out.push_str(&c);
        push_string(s, self.out);
        if !c.is_empty() {
            self.out.push_str("\x1b[0m");
        }
    }

    // jaq colors a key with the key color, or as a string when the key color is empty.
    fn key(&mut self, k: &str) {
        let kind = if self.color(KEY).is_empty() { STR } else { KEY };
        self.string(kind, k);
    }

    fn pad(&mut self, level: usize) {
        if let Some(ind) = self.layout.indent {
            for _ in 0..level {
                self.out.push_str(ind);
            }
        }
    }

    fn entries<'v>(&self, m: &'v Map) -> Vec<&'v (Rc<String>, Value)> {
        let mut es: Vec<&(Rc<String>, Value)> = m.entries().iter().collect();
        if self.layout.sort_keys {
            es.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
        }
        es
    }

    /// The value after a block `-` or `key:`: nested collections start on the next line.
    fn nested(&mut self, v: &Value, level: usize, more: bool) {
        if is_nonempty_container(v) {
            self.out.push('\n');
        } else {
            self.out.push(' ');
        }
        self.value(v, level + 1);
        if more {
            self.out.push('\n');
        }
    }

    fn value(&mut self, v: &Value, level: usize) {
        self.spill();
        let block = self.layout.indent.is_some();
        match v {
            Value::Null => self.styled(NULL, "null"),
            Value::False => self.styled(1, "false"),
            Value::True => self.styled(2, "true"),
            Value::Num(x) if x.is_nan() => self.styled(NUM, ".nan"),
            Value::Num(x) if x.is_infinite() => self.styled(NUM, if *x > 0.0 { ".inf" } else { "-.inf" }),
            Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..) => {
                let mut t = String::new();
                json::dump_number(v, &mut t);
                self.styled(NUM, &t);
            }
            Value::Str(_) | Value::Tiny(..) => self.string(STR, v.as_str().unwrap_or("")),
            Value::Bytes(b) => self.styled(STR, &format!("!!binary {}", crate::builtins::base64_encode(b))),
            Value::Arr(a) if block && !a.is_empty() => {
                let n = a.len();
                for (i, x) in a.iter().enumerate() {
                    self.pad(level);
                    self.styled(ARR, "-");
                    self.nested(x, level, i + 1 < n);
                }
            }
            Value::Obj(o) if block && o.len() > 0 => {
                let es = self.entries(o);
                let n = es.len();
                for (i, (k, x)) in es.into_iter().enumerate() {
                    self.pad(level);
                    self.key(k);
                    self.styled(OBJ, ":");
                    self.nested(x, level, i + 1 < n);
                }
            }
            Value::Arr(a) => {
                self.styled(ARR, "[");
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        self.out.push_str(", ");
                    }
                    self.value(x, level + 1);
                }
                self.styled(ARR, "]");
            }
            Value::Obj(o) => {
                self.styled(OBJ, "{");
                for (i, (k, x)) in self.entries(o).into_iter().enumerate() {
                    if i > 0 {
                        self.out.push_str(", ");
                    }
                    self.key(k);
                    self.styled(OBJ, ":");
                    self.out.push(' ');
                    self.value(x, level + 1);
                }
                self.styled(OBJ, "}");
            }
        }
    }
}

fn push_string(s: &str, out: &mut String) {
    if !must_quote(s.as_bytes()) {
        out.push_str(s);
        return;
    }
    out.push('"');
    let b = s.as_bytes();
    let mut start = 0;
    for (i, &c) in b.iter().enumerate() {
        let esc = match c {
            0x08 => "\\b",
            0x0c => "\\f",
            b'\t' => "\\t",
            b'\n' => "\\n",
            b'\r' => "\\r",
            b'\\' => "\\\\",
            b'"' => "\\\"",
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

// YAML 1.2's ns-plain-one-line, on bytes: whether `s` reads back as this plain scalar.
fn plain_one_line(s: &[u8]) -> bool {
    let c_indicator = |c: u8| b"-?:,[]{}#&*!|>'\"%@`".contains(&c);
    let printable = |c: u8| c.is_ascii_control() == b"\t\n\r".contains(&c);
    let nb_char = |c: u8| printable(c) && !is_break(c);
    let ns_char = |c: u8| nb_char(c) && !is_blank(c);
    let safe = |c: u8| ns_char(c) && !is_flow(c);
    let first = |c: u8, next: Option<u8>| (ns_char(c) && !c_indicator(c)) || (b"?:-".contains(&c) && next.is_some_and(safe));
    let plain_char = |prev: u8, c: u8, next: Option<u8>| {
        (safe(c) && c != b':' && c != b'#') || (ns_char(prev) && c == b'#') || (c == b':' && next.is_some_and(safe))
    };
    if s.is_empty() || !first(s[0], s.get(1).copied()) {
        return false;
    }
    let mut i = 1;
    while i < s.len() {
        let c = s[i];
        if !is_blank(c) && !plain_char(s[i - 1], c, s.get(i + 1).copied()) {
            return false;
        }
        i += 1;
    }
    true
}

fn must_quote(s: &[u8]) -> bool {
    const WORDS: [&str; 27] = [
        "null", "Null", "NULL", "on", "On", "ON", "off", "Off", "OFF", "yes", "Yes", "YES", "no", "No", "NO", "True", "TRUE", "true",
        "False", "FALSE", "false", ".inf", ".Inf", ".INF", ".nan", ".NaN", ".NAN",
    ];
    let unsigned = s.strip_prefix(b"-").unwrap_or(s);
    s == b"~"
        || s == b"---"
        || s == b"..."
        || unsigned.first().is_some_and(|c| c.is_ascii_digit())
        || WORDS.iter().any(|w| w.as_bytes() == s)
        || !plain_one_line(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> String {
        match parse(text) {
            Ok(vs) => vs.iter().map(json::to_json).collect::<Vec<_>>().join("\n"),
            Err(e) => format!("error: {}", e),
        }
    }

    fn yaml(json_text: &str) -> String {
        let v = json::parse_one(json_text).unwrap();
        let mut s = String::new();
        write(&v, &mut s).unwrap();
        s
    }

    #[test]
    fn scalars() {
        assert_eq!(read("a: 1\nb: 0x1F\nc: 1.\nd: .5\ne: 00\nf: 1_000\ng: ~\nh: True\n"), r#"{"a":1,"b":31,"c":1.0,"d":0.5,"e":"00","f":"1_000","g":null,"h":true}"#);
        assert_eq!(read("x: +0x-5\ny: -0\nz: 0b11\nw: 0o17\n"), r#"{"x":-5,"y":0,"z":3,"w":15}"#);
        assert_eq!(read("x: 0x123456789012345678901234567890"), r#"{"x":94522879687365475552814062743484560}"#);
        assert_eq!(read("- !!str 1\n- !!float 2\n- ! 3\n- !foo 4\n- !!binary aGVsbG8=\n"), r#"["1",2,3,4,"hello"]"#);
        assert_eq!(read("x: !!int \"12\""), r#"error: scalar "12" encountered with unknown tag int (1:9)"#);
        assert_eq!(read("x: !!null 1"), r#"error: scalar "1" is incompatible with tag null (1:10)"#);
    }

    #[test]
    fn structure() {
        assert_eq!(read("a: &x [1, {b: c}]\nd: *x\n"), r#"{"a":[1,{"b":"c"}],"d":[1,{"b":"c"}]}"#);
        assert_eq!(read("--- a\n--- b\n...\n"), "\"a\"\n\"b\"");
        assert_eq!(read(""), "");
        assert_eq!(read("1: a\ntrue: b\n~: c\n"), r#"{"1":"a","true":"b","null":"c"}"#);
        assert_eq!(read("? [x]\n: y\n"), "error: object keys must be strings, not an array (1:2)");
        assert_eq!(read("a: |\n  x\n  y\nb: >-\n  p\n  q\n\n"), r#"{"a":"x\ny\n","b":"p q"}"#);
        assert_eq!(read("[a: b, c]"), r#"[{"a":"b"},"c"]"#);
        assert_eq!(read("a: 'it''s'\nb: \"t\\tu\\x41\"\n"), r#"{"a":"it's","b":"t\tuA"}"#);
        assert_eq!(read("a\n---\n[\n---\nb\n"), "error: while parsing a node, did not find expected node content at byte 8 line 4 column 1");
        assert_eq!(read("a: &x [*x]"), "error: while parsing node, found unknown anchor at byte 7 line 1 column 8");
        assert_eq!(parse_docs("a\n---\n[").0.len(), 1);
    }

    #[test]
    fn writing() {
        assert_eq!(yaml(r#"{"a":[1,{"b":null,"c":[]}],"d":{},"e":"x y","f":"1"}"#), "a:\n  - 1\n  -\n    b: null\n    c: []\nd: {}\ne: x y\nf: \"1\"");
        assert_eq!(yaml(r##"["a\nb", "", "-", "-a", "a: b", "a:b", "#x", "~", "yes", "\u007f"]"##), "- \"a\\nb\"\n- \"\"\n- \"-\"\n- -a\n- \"a: b\"\n- a:b\n- \"#x\"\n- \"~\"\n- \"yes\"\n- \"\\u007f\"");
        let v = json::parse_one(r#"{"b":[1,{"c":2}],"a":"x"}"#).unwrap();
        let mut s = String::new();
        write_with(&v, &Layout { indent: None, sort_keys: true, colors: None }, &mut s);
        assert_eq!(s, "{a: x, b: [1, {c: 2}]}");
        assert_eq!(to_flow(&v), "{b: [1, {c: 2}], a: x}");
        assert_eq!(to_flow(&json::parse_one(r#""a\nb""#).unwrap()), r#""a\nb""#);
        let input = json::parse_one(r#""[""#).unwrap();
        let e = parse("[").unwrap_err();
        assert_eq!(from_error(&input, &e), "cannot parse \"[\" as YAML: while parsing a node, did not find expected node content at byte 1 line 2 column 1");
        s.clear();
        let c = default_colors();
        write_with(&json::parse_one(r#"{"a":[1]}"#).unwrap(), &Layout { indent: Some("  "), sort_keys: false, colors: Some(&c) }, &mut s);
        assert_eq!(s, "\x1b[1;34ma\x1b[0m\x1b[1;39m:\x1b[0m\n  \x1b[1;39m-\x1b[0m \x1b[39m1\x1b[0m");
    }

    #[test]
    fn must_quote_cases() {
        for s in ["~", "null", "on", "off", "true", "false", "- a", "-,a", "a # bla", "a: 1", "-1", "1x", ""] {
            assert!(must_quote(s.as_bytes()), "{}", s);
        }
        for s in ["nul", "trues", "_foo", "foo-bar", "What hath God wrought?", "a# bla", "a:1", "(a)", "a > b || c && d", "Sure?", "-a1"] {
            assert!(!must_quote(s.as_bytes()), "{}", s);
        }
    }
}
