//! JSON reading and writing, following jq's jv_parse.c and jv_print.c.

mod fast;

use crate::num;
use crate::value::{Map, Value};
pub use fast::KeyCache;
use fast::Fast;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
enum Last {
    None,
    OpenArray,
    OpenObject,
    Colon,
    Comma,
    Value,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Normal,
    Str,
    StrEscape,
    WaitRs,
}

enum Frame {
    Arr(Vec<Value>),
    Obj(Map),
    Key(Rc<String>),
}

/// What the parser yields: a value, or an error that jq would print.
pub enum Parsed {
    Value(Value),
    Error(Value),
}

/// An incremental parser over byte chunks. Streaming mode yields jq's `[path, leaf]` events.
pub struct Parser {
    streaming: bool,
    stream_errors: bool,
    seq: bool,
    /// Reject number literals that aren't JSON (`01`, `.5`, `nan`), as `--strict` asks.
    pub strict: bool,
    stack: Vec<Frame>,
    path: Vec<Value>,
    last: Last,
    output: Option<Vec<Value>>,
    next: Option<Value>,
    token: Vec<u8>,
    line: i64,
    column: i64,
    st: State,
    last_ws: bool,
    bom: u8,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
    dead: bool,
    /// Where the fast path stopped in a value cut off by the end of the buffer.
    resume: Option<fast::Resume>,
    /// How far the cut token of `resume` is scanned, so one cut by many blocks is scanned once.
    cut: Option<fast::Scan>,
    /// The value `resume` holds is a top-level string whose quote is consumed: its body starts at `pos`.
    in_text: bool,
    /// The decoded body of an `in_text` string with escapes, in text_out[..text_len].
    text_out: Vec<u8>,
    text_len: usize,
    /// Absolute offsets of a run of input known to hold no quote, backslash or control byte.
    plain: (u64, u64),
    keys: KeyCache,
    scratch: fast::Scratch,
    // Ids for Value::Short, taken from the global count a block at a time.
    ids: u32,
    ids_end: u32,
    /// Absolute offset of buf[0], and the newlines and last line start before it.
    base: u64,
    base_nl: u64,
    base_line_start: u64,
    /// Newlines already counted in buf[..counted], and the offset after the last one, so feed needn't count them again.
    counted: usize,
    counted_nl: u64,
    counted_line_start: Option<u64>,
}

const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
const BOM_DONE: u8 = 3;
const BOM_BAD: u8 = 0xff;

impl Parser {
    pub fn new(streaming: bool, seq: bool, stream_errors: bool) -> Parser {
        Parser::with_keys(streaming, seq, stream_errors, KeyCache::new())
    }

    fn with_keys(streaming: bool, seq: bool, stream_errors: bool, keys: KeyCache) -> Parser {
        Parser {
            streaming,
            stream_errors: stream_errors && streaming,
            seq,
            strict: false,
            stack: Vec::new(),
            path: Vec::new(),
            last: Last::None,
            output: None,
            next: None,
            token: Vec::new(),
            line: 1,
            column: 0,
            st: if seq { State::WaitRs } else { State::Normal },
            last_ws: false,
            bom: 0,
            buf: Vec::new(),
            pos: 0,
            eof: false,
            dead: false,
            resume: None,
            cut: None,
            in_text: false,
            text_out: Vec::new(),
            text_len: 0,
            plain: (0, 0),
            keys,
            scratch: fast::Scratch::default(),
            ids: 0,
            ids_end: 0,
            base: 0,
            base_nl: 0,
            base_line_start: 0,
            counted: 0,
            counted_nl: 0,
            counted_line_start: None,
        }
    }

    /// Adds input. `last` marks the end of all input.
    pub fn feed(&mut self, data: &[u8], last: bool) {
        if self.pos > 0 {
            let at = self.pos;
            self.drop_front(at);
            self.buf.drain(0..at);
        }
        let mut i = 0;
        while i < data.len() && self.bom < BOM_DONE {
            if data[i] == BOM[self.bom as usize] {
                self.bom += 1;
                i += 1;
            } else {
                self.bom = if self.bom == 0 { BOM_DONE } else { BOM_BAD };
                break;
            }
        }
        if !self.dead {
            self.buf.extend_from_slice(&data[i..]);
        }
        if last {
            if self.in_text {
                // The jq-exact scanner reports the unfinished string.
                self.in_text = false;
                self.text_out = Vec::new();
                self.resume = None;
                self.cut = None;
                self.st = State::Str;
            }
            self.eof = true;
        }
    }

    /// The input not yet parsed, lent out so more can be read straight into it; `put_buf` gives it back.
    pub fn take_buf(&mut self) -> Vec<u8> {
        if self.pos > 0 {
            let at = self.pos;
            self.drop_front(at);
            self.buf.drain(0..at);
        }
        std::mem::take(&mut self.buf)
    }

    /// Takes back the buffer from `take_buf`, with whole fgets chunks added; b[from..to] holds no quote, backslash or control byte.
    pub fn put_buf(&mut self, b: Vec<u8>, from: usize, to: usize) {
        self.buf = b;
        self.plain = (self.base + from as u64, self.base + to as u64);
    }

    // Counts buf[..at] as gone, at most up to pos; the caller removes those bytes.
    fn drop_front(&mut self, at: usize) {
        if self.counted > at && first_newline(&self.buf[at..self.counted]).is_none() {
            self.counted = at;
        } else if self.counted > at {
            self.counted = 0;
            self.counted_nl = 0;
            self.counted_line_start = None;
        }
        let from = self.counted;
        let gone = &self.buf[from..at];
        self.base_nl += self.counted_nl + count_newlines(gone) as u64;
        match last_newline(gone) {
            Some(i) => self.base_line_start = self.base + (from + i) as u64 + 1,
            None => {
                if let Some(at) = self.counted_line_start {
                    self.base_line_start = at;
                }
            }
        }
        self.counted = 0;
        self.counted_nl = 0;
        self.counted_line_start = None;
        self.base += at as u64;
        self.pos -= at;
    }

    fn short_id(&mut self) -> u32 {
        if self.ids == self.ids_end {
            self.ids = Value::reserve_short_ids(4096);
            self.ids_end = self.ids.wrapping_add(4096);
        }
        let id = self.ids;
        self.ids = id.wrapping_add(1);
        id
    }

    /// A scanned number token as a value.
    fn number(&mut self, t: num::Token) -> Value {
        match t {
            num::Token::Short(x, s) => Value::Short(s, self.short_id(), x),
            num::Token::Kept(n) => number_value(n),
        }
    }

    /// Whether the parser holds only white space: no partial value, error or output pending.
    pub fn idle(&self) -> bool {
        if self.dead {
            return true;
        }
        let mut i = self.pos;
        while i < self.buf.len() {
            if !matches!(self.buf[i], b' ' | b'\t' | b'\n' | b'\r') {
                return false;
            }
            i += 1;
        }
        !self.streaming
            && !self.seq
            && self.bom == BOM_DONE
            && self.st == State::Normal
            && self.stack.is_empty()
            && self.token.is_empty()
            && self.next.is_none()
            && self.output.is_none()
            && self.resume.is_none()
    }

    fn reset(&mut self) {
        if self.streaming {
            self.path.clear();
        }
        self.last = Last::None;
        self.output = None;
        self.next = None;
        self.stack.clear();
        self.token.clear();
        self.st = State::Normal;
    }

    fn error(&self, msg: String) -> Parsed {
        if self.stream_errors {
            // jq hands --stream-errors errors to the program as ordinary [message, path] inputs.
            Parsed::Value(Value::arr(vec![Value::string(msg), Value::arr(self.path.clone())]))
        } else {
            Parsed::Error(Value::string(msg))
        }
    }

    /// The next value, an error, or `None` when more input is needed (or input is done).
    pub fn next(&mut self) -> Option<Parsed> {
        if self.eof && self.pos >= self.buf.len() && self.st == State::Normal && self.stack.is_empty() && self.path.is_empty() && self.next.is_none() && self.token.is_empty() && self.output.is_none() {
            self.dead = true;
            return None;
        }
        if self.dead {
            return None;
        }
        if self.bom == BOM_BAD {
            if !self.seq {
                self.dead = true;
                return Some(Parsed::Error(Value::str("Malformed BOM")));
            }
            self.reset();
            self.st = State::WaitRs;
            self.bom = BOM_DONE;
        }
        if self.streaming {
            if let Some(v) = self.stream_done() {
                return Some(Parsed::Value(v));
            }
        }
        if !self.streaming && !self.seq && self.st == State::Normal && self.stack.is_empty() && self.token.is_empty() && self.next.is_none() {
            match self.fast() {
                Fast::Done(v) => return Some(Parsed::Value(v)),
                Fast::NeedMore => return None,
                Fast::Fallback => {}
            }
        }
        let mut ch = 0u8;
        let mut msg: Option<String> = None;
        let mut produced: Option<Value> = None;
        while msg.is_none() && produced.is_none() && self.pos < self.buf.len() {
            ch = self.buf[self.pos];
            self.pos += 1;
            if self.st == State::WaitRs {
                if ch == b'\n' {
                    self.line += 1;
                    self.column = 0;
                } else {
                    self.column += 1;
                }
                if ch == 0x1e {
                    self.st = State::Normal;
                }
                continue;
            }
            match self.scan(ch) {
                Ok(v) => produced = v,
                Err(m) => msg = Some(m),
            }
        }
        if let Some(v) = produced {
            return Some(Parsed::Value(v));
        }
        if let Some(m) = msg {
            if ch != 0x1e && self.seq {
                let e = self.error(format!("{} at line {}, column {} (need RS to resync)", m, self.line, self.column));
                self.reset();
                self.st = State::WaitRs;
                return Some(e);
            }
            let e = self.error(format!("{} at line {}, column {}", m, self.line, self.column));
            self.reset();
            if !self.seq {
                if self.stream_errors {
                    // jq throws the rest of this buffer away and goes on with the next one.
                    self.pos = self.buf.len();
                } else {
                    self.dead = true;
                }
            }
            return Some(e);
        }
        if !self.eof {
            return None;
        }
        self.at_eof()
    }

    fn at_eof(&mut self) -> Option<Parsed> {
        self.dead = true;
        if self.st == State::WaitRs {
            // jq reports this even for empty --seq input.
            return Some(self.error(format!("Unfinished abandoned text at EOF at line {}, column {}", self.line, self.column)));
        }
        if self.st != State::Normal {
            let e = self.error(format!("Unfinished string at EOF at line {}, column {}", self.line, self.column));
            self.reset();
            return Some(e);
        }
        if let Err(m) = self.check_literal() {
            let e = self.error(format!("{} at EOF at line {}, column {}", m, self.line, self.column));
            self.reset();
            return Some(e);
        }
        let open = if self.streaming { !self.path.is_empty() } else { !self.stack.is_empty() };
        if open {
            let e = self.error(format!("Unfinished JSON term at EOF at line {}, column {}", self.line, self.column));
            self.reset();
            return Some(e);
        }
        let v = self.next.take()?;
        if self.seq && !self.last_ws && v.kind() == crate::value::Kind::Number {
            return Some(self.error(format!("Potentially truncated top-level numeric value at EOF at line {}, column {}", self.line, self.column)));
        }
        if self.streaming {
            return Some(Parsed::Value(Value::arr(vec![Value::arr(self.path.clone()), v])));
        }
        Some(Parsed::Value(v))
    }

    fn scan(&mut self, ch: u8) -> Result<Option<Value>, String> {
        self.column += 1;
        if ch == b'\n' {
            self.line += 1;
            self.column = 0;
        }
        if self.seq && ch == 0x1e {
            if self.truncated() {
                if self.check_literal().is_ok() && self.top_num() {
                    return Err("Potentially truncated top-level numeric value".to_string());
                }
                return Err("Truncated value".to_string());
            }
            self.check_literal()?;
            if self.st == State::Normal {
                if let Some(v) = self.done() {
                    return Ok(Some(v));
                }
            }
            self.reset();
            return Ok(None);
        }
        let mut answer = None;
        self.last_ws = false;
        if self.st == State::Normal {
            let cls = classify(ch);
            if cls == Class::Space {
                self.last_ws = true;
            }
            if cls != Class::Literal {
                self.check_literal()?;
                if let Some(v) = self.done() {
                    answer = Some(v);
                }
            }
            match cls {
                Class::Literal => self.token.push(ch),
                Class::Space => {}
                Class::Quote => self.st = State::Str,
                Class::Structure => {
                    if self.streaming { self.stream_token(ch)? } else { self.parse_token(ch)? }
                }
            }
            if answer.is_none() {
                answer = self.done();
            }
        } else if ch == b'"' && self.st == State::Str {
            self.found_string()?;
            self.st = State::Normal;
            answer = self.done();
        } else {
            self.token.push(ch);
            self.st = if ch == b'\\' && self.st == State::Str { State::StrEscape } else { State::Str };
        }
        Ok(answer)
    }

    fn truncated(&self) -> bool {
        if self.streaming {
            let k = match &self.next {
                Some(v) => matches!(v, Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..) | Value::True | Value::False | Value::Null),
                None => false,
            };
            !self.path.is_empty() || k
        } else {
            !self.last_ws && (!self.stack.is_empty() || !self.token.is_empty() || matches!(self.next, Some(Value::Num(_)) | Some(Value::Lit(_)) | Some(Value::Short(..)) | Some(Value::Dec(..))))
        }
    }

    fn top_num(&self) -> bool {
        let empty = if self.streaming { self.path.is_empty() } else { self.stack.is_empty() };
        empty && matches!(self.next, Some(Value::Num(_)) | Some(Value::Lit(_)) | Some(Value::Short(..)) | Some(Value::Dec(..)))
    }

    fn done(&mut self) -> Option<Value> {
        if self.streaming {
            return self.stream_done();
        }
        if self.stack.is_empty() && self.next.is_some() {
            return self.next.take();
        }
        None
    }

    fn stream_done(&mut self) -> Option<Value> {
        if self.path.is_empty() && self.next.is_some() {
            let v = self.next.take()?;
            return Some(Value::arr(vec![Value::Arr(Rc::new(Vec::new())), v]));
        }
        let out = self.output.take()?;
        if out.len() > 2 {
            let first = out[0].clone();
            self.output = Some(vec![first]);
            return Some(Value::arr(vec![out[0].clone(), out[1].clone()]));
        }
        Some(Value::arr(out))
    }

    fn set_next(&mut self, v: Value) -> Result<(), String> {
        if self.next.is_some() || (self.streaming && self.last == Last::Value) {
            return Err("Expected separator between values".to_string());
        }
        if self.streaming {
            self.last = if self.path.is_empty() { Last::None } else { Last::Value };
        }
        self.next = Some(v);
        Ok(())
    }

    fn parse_token(&mut self, ch: u8) -> Result<(), String> {
        match ch {
            b'[' | b'{' => {
                if self.stack.len() >= MAX_DEPTH {
                    return Err("Exceeds depth limit for parsing".to_string());
                }
                if self.next.is_some() {
                    return Err("Expected separator between values".to_string());
                }
                self.stack.push(if ch == b'[' { Frame::Arr(Vec::new()) } else { Frame::Obj(Map::new()) });
            }
            b':' => {
                let next = match self.next.take() {
                    Some(v) => v,
                    None => return Err("Expected string key before ':'".to_string()),
                };
                if !matches!(self.stack.last(), Some(Frame::Obj(_))) {
                    self.next = Some(next);
                    return Err("':' not as part of an object".to_string());
                }
                match next.rc_string() {
                    Some(s) => self.stack.push(Frame::Key(s)),
                    None => {
                        let v = next;
                        self.next = Some(v);
                        return Err("Object keys must be strings".to_string());
                    }
                }
            }
            b',' => {
                if self.next.is_none() {
                    return Err("Expected value before ','".to_string());
                }
                if self.stack.is_empty() {
                    return Err("',' not as part of an object or array".to_string());
                }
                match self.stack.last() {
                    Some(Frame::Arr(_)) => {
                        let v = self.next.take().unwrap_or(Value::Null);
                        if let Some(Frame::Arr(a)) = self.stack.last_mut() {
                            a.push(v);
                        }
                    }
                    Some(Frame::Key(_)) => self.close_pair(),
                    _ => return Err("Objects must consist of key:value pairs".to_string()),
                }
            }
            b']' => {
                match self.stack.last() {
                    Some(Frame::Arr(a)) => {
                        if self.next.is_none() && !a.is_empty() {
                            return Err("Expected another array element".to_string());
                        }
                    }
                    _ => return Err("Unmatched ']'".to_string()),
                }
                let v = self.next.take();
                if let Some(Frame::Arr(mut a)) = self.stack.pop() {
                    if let Some(v) = v {
                        a.push(v);
                    }
                    self.next = Some(Value::arr(a));
                }
            }
            b'}' => {
                if self.stack.is_empty() {
                    return Err("Unmatched '}'".to_string());
                }
                if self.next.is_some() {
                    if !matches!(self.stack.last(), Some(Frame::Key(_))) {
                        return Err("Objects must consist of key:value pairs".to_string());
                    }
                    self.close_pair();
                } else {
                    match self.stack.last() {
                        Some(Frame::Obj(m)) => {
                            if m.len() != 0 {
                                return Err("Expected another key-value pair".to_string());
                            }
                        }
                        _ => return Err("Unmatched '}'".to_string()),
                    }
                }
                if let Some(Frame::Obj(m)) = self.stack.pop() {
                    self.next = Some(Value::obj(m));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn close_pair(&mut self) {
        let v = self.next.take().unwrap_or(Value::Null);
        if let Some(Frame::Key(k)) = self.stack.pop() {
            if let Some(Frame::Obj(m)) = self.stack.last_mut() {
                m.insert(k, v);
            }
        }
    }

    fn last_path_is_index(&self) -> bool {
        matches!(self.path.last(), Some(Value::Num(_)))
    }

    fn stream_token(&mut self, ch: u8) -> Result<(), String> {
        match ch {
            b'[' => {
                if self.next.is_some() {
                    return Err("Expected a separator between values".to_string());
                }
                if self.last == Last::OpenObject {
                    return Err("Expected string key after '{', not '['".to_string());
                }
                if self.last == Last::Comma && !self.last_path_is_index() {
                    return Err("Expected string key after ',' in object, not '['".to_string());
                }
                self.path.push(Value::Num(0.0));
                self.last = Last::OpenArray;
            }
            b'{' => {
                if self.last == Last::Value {
                    return Err("Expected a separator between values".to_string());
                }
                if self.last == Last::OpenObject {
                    return Err("Expected string key after '{', not '{'".to_string());
                }
                if self.last == Last::Comma && !self.last_path_is_index() {
                    return Err("Expected string key after ',' in object, not '{'".to_string());
                }
                self.path.push(Value::Null);
                self.last = Last::OpenObject;
            }
            b':' => {
                if self.path.is_empty() || self.last_path_is_index() {
                    return Err("':' not as part of an object".to_string());
                }
                if self.next.is_none() || self.last == Last::None {
                    return Err("Expected string key before ':'".to_string());
                }
                if !matches!(self.next, Some(Value::Str(_) | Value::Tiny(..))) {
                    return Err("Object keys must be strings".to_string());
                }
                if self.last != Last::Value {
                    return Err("':' should follow a key".to_string());
                }
                self.last = Last::Colon;
                let k = self.next.take().unwrap_or(Value::Null);
                if let Some(slot) = self.path.last_mut() {
                    *slot = k;
                }
            }
            b',' => {
                if self.last != Last::Value {
                    return Err("Expected value before ','".to_string());
                }
                if self.path.is_empty() {
                    return Err("',' not as part of an object or array".to_string());
                }
                let last = self.path[self.path.len() - 1].clone();
                match last {
                    Value::Num(i) => {
                        if let Some(v) = self.next.take() {
                            self.output = Some(vec![Value::arr(self.path.clone()), v]);
                        }
                        let n = self.path.len();
                        self.path[n - 1] = Value::Num(i + 1.0);
                    }
                    Value::Str(_) | Value::Tiny(..) => {
                        if let Some(v) = self.next.take() {
                            self.output = Some(vec![Value::arr(self.path.clone()), v]);
                        }
                        let n = self.path.len();
                        self.path[n - 1] = Value::Null;
                    }
                    _ => return Err("Objects must consist of key:value pairs".to_string()),
                }
                self.last = Last::Comma;
            }
            b']' => {
                if self.path.is_empty() {
                    return Err("Unmatched ']' at the top-level".to_string());
                }
                if self.last == Last::Comma {
                    return Err("Expected another array element".to_string());
                }
                if !self.last_path_is_index() {
                    return Err("Unmatched ']' in the middle of an object".to_string());
                }
                if let Some(v) = self.next.take() {
                    self.output = Some(vec![Value::arr(self.path.clone()), v, Value::True]);
                } else if self.last != Last::OpenArray {
                    self.output = Some(vec![Value::arr(self.path.clone())]);
                }
                self.path.pop();
                if self.last == Last::OpenArray {
                    self.output = Some(vec![Value::arr(self.path.clone()), Value::arr(Vec::new())]);
                }
                self.last = if self.path.is_empty() { Last::None } else { Last::Value };
            }
            b'}' => {
                if self.path.is_empty() {
                    return Err("Unmatched '}' at the top-level".to_string());
                }
                if self.last == Last::Comma {
                    return Err("Expected another key:value pair".to_string());
                }
                let is_index = self.last_path_is_index();
                if is_index {
                    return Err("Unmatched '}' in the middle of an array".to_string());
                }
                if let Some(v) = self.next.take() {
                    if !matches!(self.path.last(), Some(Value::Str(_) | Value::Tiny(..))) {
                        self.next = Some(v);
                        return Err("Objects must consist of key:value pairs".to_string());
                    }
                    self.output = Some(vec![Value::arr(self.path.clone()), v, Value::True]);
                } else {
                    match self.last {
                        Last::Colon => return Err("Missing value in key:value pair".to_string()),
                        Last::Comma => return Err("Expected another key-value pair".to_string()),
                        Last::OpenArray => return Err("Unmatched '}' in the middle of an array".to_string()),
                        Last::Value | Last::OpenObject => {}
                        _ => return Err("Unmatched '}'".to_string()),
                    }
                    if self.last != Last::OpenObject {
                        self.output = Some(vec![Value::arr(self.path.clone())]);
                    }
                }
                self.path.pop();
                if self.last == Last::OpenObject {
                    self.output = Some(vec![Value::arr(self.path.clone()), Value::obj(Map::new())]);
                }
                self.last = if self.path.is_empty() { Last::None } else { Last::Value };
            }
            _ => {}
        }
        Ok(())
    }

    fn found_string(&mut self) -> Result<(), String> {
        let s = decode_string(&self.token)?;
        self.token.clear();
        self.set_next(Value::string(s))
    }

    fn check_literal(&mut self) -> Result<(), String> {
        if self.token.is_empty() {
            return Ok(());
        }
        let t = &self.token;
        let pattern: Option<(&[u8], Value)> = match t[0] {
            b't' => Some((b"true", Value::True)),
            b'f' => Some((b"false", Value::False)),
            b'\'' => return Err("Invalid string literal; expected \", but got '".to_string()),
            b'n' if t.len() > 1 && t[1] == b'u' => Some((b"null", Value::Null)),
            _ => None,
        };
        let v = match pattern {
            Some((p, v)) => {
                if t.as_slice() != p {
                    return Err("Invalid literal".to_string());
                }
                v
            }
            None => match num::scan_dec(t) {
                Some(d) => Value::dec(d, self.short_id()),
                None => match num::scan_number(t, self.strict) {
                    Some(n) => self.number(n),
                    None => return Err("Invalid numeric literal".to_string()),
                },
            },
        };
        self.token.clear();
        self.set_next(v)
    }
}

fn has_newline(w: u64) -> bool {
    let x = w ^ 0x0a0a_0a0a_0a0a_0a0a;
    x.wrapping_sub(0x0101_0101_0101_0101) & !x & 0x8080_8080_8080_8080 != 0
}

fn word(b: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(a)
}

// Flags the bytes of w that are a quote, a backslash or below 0x20; the lowest flag is always a real one.
fn text_stops(w: u64) -> u64 {
    let q = w ^ 0x2222_2222_2222_2222;
    let s = w ^ 0x5c5c_5c5c_5c5c_5c5c;
    let ones = 0x0101_0101_0101_0101u64;
    (q.wrapping_sub(ones) & !q | s.wrapping_sub(ones) & !s | w.wrapping_sub(0x2020_2020_2020_2020) & !w) & 0x8080_8080_8080_8080
}

/// The first index from `at` holding a quote, a backslash or a control byte, or `b.len()`.
pub fn text_stop(b: &[u8], mut at: usize) -> usize {
    while at + 8 <= b.len() {
        let m = text_stops(word(b, at));
        if m != 0 {
            return at + (m.trailing_zeros() / 8) as usize;
        }
        at += 8;
    }
    while at < b.len() && b[at] != b'"' && b[at] != b'\\' && b[at] >= 0x20 {
        at += 1;
    }
    at
}

/// Where the first newline in `b` is, checking eight bytes at a time.
pub fn first_newline(b: &[u8]) -> Option<usize> {
    let mut at = 0;
    while at + 8 <= b.len() && !has_newline(word(b, at)) {
        at += 8;
    }
    match b[at..].iter().position(|c| *c == b'\n') {
        Some(k) => Some(at + k),
        None => None,
    }
}

/// How many newlines `b` holds. Counting into a byte per run of 255 lets LLVM use byte lanes.
pub fn count_newlines(b: &[u8]) -> usize {
    let mut total = 0;
    for run in b.chunks(255) {
        total += run.iter().fold(0u8, |n, c| n + (*c == b'\n') as u8) as usize;
    }
    total
}

/// Where the last newline in `b` is, checking eight bytes at a time.
pub fn last_newline(b: &[u8]) -> Option<usize> {
    let mut end = b.len();
    while end >= 8 && !has_newline(word(b, end - 8)) {
        end -= 8;
    }
    b[..end].iter().rposition(|c| *c == b'\n')
}

/// jq's parser depth limit is kept so hostile input can't exhaust memory one bracket at a time.
pub const MAX_DEPTH: usize = 10000;

/// Wraps a parsed number, keeping its literal only when jq would print it.
pub fn number_value(n: num::Number) -> Value {
    if n.literal.is_some() {
        Value::Lit(Rc::new(n))
    } else {
        Value::Num(n.value)
    }
}

/// A scanned number token as a value.
pub fn token_value(t: num::Token) -> Value {
    match t {
        num::Token::Short(x, s) => Value::short(x, s),
        num::Token::Kept(n) => number_value(n),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Literal,
    Space,
    Structure,
    Quote,
}

fn classify(c: u8) -> Class {
    match c {
        b' ' | b'\t' | b'\r' | b'\n' => Class::Space,
        b'"' => Class::Quote,
        b'[' | b',' | b']' | b'{' | b':' | b'}' => Class::Structure,
        _ => Class::Literal,
    }
}

fn hex4(b: &[u8]) -> Option<u32> {
    let mut r = 0u32;
    for &c in b {
        let n = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => return None,
        };
        r = (r << 4) | n as u32;
    }
    Some(r)
}

/// Decodes the inside of a JSON string literal.
pub fn decode_string(t: &[u8]) -> Result<String, String> {
    if text_stop(t, 0) == t.len() {
        return Ok(utf8_lossy(t.to_vec()));
    }
    let mut out = vec![0u8; t.len()];
    let mut i = 0;
    let mut o = 0;
    loop {
        let (ni, no, run) = decode_run(t, i, &mut out, o, true);
        i = ni;
        o = no;
        match run {
            Run::End => break,
            Run::Quote => {
                out[o] = b'"';
                o += 1;
                i += 1;
            }
            Run::Ctrl => return Err("Invalid string: control characters from U+0000 through U+001F must be escaped".to_string()),
            Run::Bad(m) => return Err(m.to_string()),
        }
    }
    out.truncate(o);
    Ok(utf8_lossy(out))
}

/// Where a run of string decoding stopped.
pub enum Run {
    /// At the end of the input, or at an escape it cuts off.
    End,
    Quote,
    Ctrl,
    Bad(&'static str),
}

/// Decodes t[i..] into out[o..] (room for t.len() - i) up to a stop; unless `whole`, an escape t cuts off waits.
pub fn decode_run(t: &[u8], mut i: usize, out: &mut [u8], mut o: usize, whole: bool) -> (usize, usize, Run) {
    loop {
        if i + 8 <= t.len() {
            // All eight bytes are stored; only those before the first quote, backslash or control byte count.
            let w = word(t, i);
            out[o..o + 8].copy_from_slice(&w.to_le_bytes());
            let m = text_stops(w);
            if m == 0 {
                i += 8;
                o += 8;
                continue;
            }
            let k = (m.trailing_zeros() / 8) as usize;
            i += k;
            o += k;
        } else {
            while i < t.len() && t[i] != b'"' && t[i] != b'\\' && t[i] >= 0x20 {
                out[o] = t[i];
                i += 1;
                o += 1;
            }
            if i >= t.len() {
                return (i, o, Run::End);
            }
        }
        if t[i] == b'"' {
            return (i, o, Run::Quote);
        }
        if t[i] < 0x20 {
            return (i, o, Run::Ctrl);
        }
        if !whole && !escape_here(t, i) {
            return (i, o, Run::End);
        }
        match escape(t, i + 1) {
            Ok((cp, next)) => {
                o = put_utf8(out, o, cp);
                i = next;
            }
            Err(m) => return (i, o, Run::Bad(m)),
        }
    }
}

// Whether t holds all of the escape whose backslash is at i.
fn escape_here(t: &[u8], i: usize) -> bool {
    if i + 1 >= t.len() {
        return false;
    }
    if t[i + 1] != b'u' {
        return true;
    }
    if i + 6 > t.len() {
        return false;
    }
    match hex4(&t[i + 2..i + 6]) {
        Some(cp) if (0xD800..=0xDBFF).contains(&cp) => i + 12 <= t.len(),
        _ => true,
    }
}

// The code point of the escape after a backslash at t[i - 1], and where it ends.
fn escape(t: &[u8], mut i: usize) -> Result<(u32, usize), &'static str> {
    if i >= t.len() {
        return Err("Expected escape character at end of string");
    }
    let e = t[i];
    i += 1;
    let byte = match e {
        b'\\' | b'"' | b'/' => e,
        b'b' => 8,
        b'f' => 12,
        b't' => b'\t',
        b'n' => b'\n',
        b'r' => b'\r',
        b'u' => {
            if i + 4 > t.len() {
                return Err("Invalid \\uXXXX escape");
            }
            let mut cp = match hex4(&t[i..i + 4]) {
                Some(h) => h,
                None => return Err("Invalid characters in \\uXXXX escape"),
            };
            i += 4;
            if (0xD800..=0xDBFF).contains(&cp) {
                if i + 6 > t.len() || t[i] != b'\\' || t[i + 1] != b'u' {
                    return Err("Invalid \\uXXXX\\uXXXX surrogate pair escape");
                }
                let lo = hex4(&t[i + 2..i + 6]).unwrap_or(0);
                if !(0xDC00..=0xDFFF).contains(&lo) {
                    return Err("Invalid \\uXXXX\\uXXXX surrogate pair escape");
                }
                i += 6;
                cp = 0x10000 + (((cp - 0xD800) << 10) | (lo - 0xDC00));
            }
            return Ok((cp, i));
        }
        _ => return Err("Invalid escape"),
    };
    Ok((byte as u32, i))
}

// Writes code point cp as UTF-8 at out[o..], a lone surrogate as U+FFFD; gives where it ends.
fn put_utf8(out: &mut [u8], o: usize, cp: u32) -> usize {
    if cp < 0x80 {
        out[o] = cp as u8;
        o + 1
    } else if cp < 0x800 {
        out[o] = 0xC0 | (cp >> 6) as u8;
        out[o + 1] = 0x80 | (cp & 0x3F) as u8;
        o + 2
    } else if cp < 0x10000 {
        let cp = if (0xD800..=0xDFFF).contains(&cp) { 0xFFFD } else { cp };
        out[o] = 0xE0 | (cp >> 12) as u8;
        out[o + 1] = 0x80 | ((cp >> 6) & 0x3F) as u8;
        out[o + 2] = 0x80 | (cp & 0x3F) as u8;
        o + 3
    } else {
        out[o] = 0xF0 | (cp >> 18) as u8;
        out[o + 1] = 0x80 | ((cp >> 12) & 0x3F) as u8;
        out[o + 2] = 0x80 | ((cp >> 6) & 0x3F) as u8;
        out[o + 3] = 0x80 | (cp & 0x3F) as u8;
        o + 4
    }
}

pub use rjq_utf8::{as_text, into_text, replace_bad, utf8_lossy, valid_prefix};

/// Parses exactly one JSON value, as jq's `fromjson` and `--argjson` do.
pub fn parse_one(text: &str) -> Result<Value, String> {
    parse_one_keys(text, &mut KeyCache::empty())
}

/// `parse_one` with a key cache kept across calls, so `fromjson` shares repeated keys.
pub fn parse_one_keys(text: &str, keys: &mut KeyCache) -> Result<Value, String> {
    let mut p = Parser::with_keys(false, false, false, KeyCache::empty());
    p.feed(text.as_bytes(), true);
    finish_one(p, keys).map_err(|m| format!("{} (while parsing '{}')", m, text))
}

/// `parse_one_keys` on a string it owns, which becomes the buffer without a copy.
pub fn parse_one_owned(text: String, keys: &mut KeyCache) -> Result<Value, String> {
    if text.as_bytes().first() == Some(&BOM[0]) {
        return parse_one_keys(&text, keys);
    }
    let mut p = Parser::with_keys(false, false, false, KeyCache::empty());
    if !text.is_empty() {
        p.bom = BOM_DONE;
    }
    p.buf = text.into_bytes();
    p.eof = true;
    match finish_one_ref(&mut p, keys) {
        Ok(v) => Ok(v),
        Err(m) => {
            let text = String::from_utf8_lossy(&p.buf).into_owned();
            Err(format!("{} (while parsing '{}')", m, text))
        }
    }
}

fn finish_one(mut p: Parser, keys: &mut KeyCache) -> Result<Value, String> {
    finish_one_ref(&mut p, keys)
}

fn finish_one_ref(p: &mut Parser, keys: &mut KeyCache) -> Result<Value, String> {
    std::mem::swap(&mut p.keys, keys);
    let first = p.next();
    let r = match first {
        Some(Parsed::Value(v)) => match p.next() {
            Some(Parsed::Value(_)) => Err("Unexpected extra JSON values".to_string()),
            Some(Parsed::Error(e)) => Err(err_text(e)),
            None => Ok(v),
        },
        Some(Parsed::Error(e)) => Err(err_text(e)),
        None => Err("Expected JSON value".to_string()),
    };
    std::mem::swap(&mut p.keys, keys);
    r
}

fn err_text(e: Value) -> String {
    e.into_string().unwrap_or_default()
}

/// Output options, as jq's dump flags.
#[derive(Clone)]
pub struct Style {
    pub pretty: bool,
    pub indent: usize,
    pub tab: bool,
    pub sort_keys: bool,
    pub ascii: bool,
    pub colors: Option<Colors>,
}

impl Style {
    pub fn compact() -> Style {
        Style { pretty: false, indent: 0, tab: false, sort_keys: false, ascii: false, colors: None }
    }
}

/// Escape sequences per kind, then the object-key color.
#[derive(Clone)]
pub struct Colors {
    pub by_kind: [String; 7],
    pub field: String,
}

pub const DEFAULT_COLORS: [&str; 8] = ["0;90", "0;39", "0;39", "0;39", "0;32", "1;39", "1;39", "1;34"];

impl Colors {
    pub fn default_set() -> Colors {
        Colors::from_codes(&DEFAULT_COLORS.iter().map(|s| s.to_string()).collect::<Vec<String>>())
    }

    fn from_codes(codes: &[String]) -> Colors {
        let esc = |c: &str| format!("\x1b[{}m", c);
        Colors {
            by_kind: [esc(&codes[0]), esc(&codes[1]), esc(&codes[2]), esc(&codes[3]), esc(&codes[4]), esc(&codes[5]), esc(&codes[6])],
            field: esc(&codes[7]),
        }
    }

    /// Parses `JQ_COLORS`; `None` if it is invalid.
    pub fn parse(spec: &str) -> Option<Colors> {
        let mut codes: Vec<String> = DEFAULT_COLORS.iter().map(|s| s.to_string()).collect();
        if spec.is_empty() {
            return Some(Colors::from_codes(&codes));
        }
        let mut i = 0;
        for part in spec.split(':') {
            if !part.bytes().all(|b| b.is_ascii_digit() || b == b';') {
                return None;
            }
            if i >= codes.len() {
                break;
            }
            if !(part.is_empty() && i > 0) {
                codes[i] = part.to_string();
            }
            i += 1;
        }
        Some(Colors::from_codes(&codes))
    }
}

const COLRESET: &str = "\x1b[0m";

fn color_index(v: &Value) -> usize {
    match v {
        Value::Null => 0,
        Value::False => 1,
        Value::True => 2,
        Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..) => 3,
        Value::Str(_) | Value::Tiny(..) | Value::Bytes(_) => 4,
        Value::Arr(_) => 5,
        Value::Obj(_) => 6,
    }
}

#[inline(never)]
fn dump_bytes(b: &[u8], ascii: bool, out: &mut String) {
    dump_string(&utf8_lossy(b.to_vec()), ascii, out);
}

pub fn dump_string(s: &str, ascii: bool, out: &mut String) {
    out.push('"');
    rjq_strings::escape(s, ascii, out);
    out.push('"');
}

pub fn dump_number(v: &Value, out: &mut String) {
    match v {
        Value::Num(x) => push_f64(*x, out),
        Value::Short(s, _, x) => num::push_short(*x, *s, out),
        Value::Lit(n) => num::push_number(n, out),
        Value::Dec(frac, neg, _, m) => num::push_dec(num::Dec { m: *m, frac: *frac, neg: *neg }, out),
        _ => {}
    }
}

// Whole numbers below 1e15 print as plain integers in jq's format, so skip the shortest-digits search.
fn push_f64(x: f64, out: &mut String) {
    if x != 0.0 && x.fract() == 0.0 && x.abs() < 1e15 {
        let mut n = x.abs() as u64;
        let mut digits = [0u8; 16];
        let mut i = digits.len();
        while n > 0 {
            i -= 1;
            digits[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        if x < 0.0 {
            out.push('-');
        }
        while i < digits.len() {
            out.push(digits[i] as char);
            i += 1;
        }
        return;
    }
    num::push_f64(x, out);
}

fn indent(style: &Style, depth: usize, out: &mut String) {
    if style.tab {
        for _ in 0..depth {
            out.push('\t');
        }
    } else {
        for _ in 0..depth * style.indent {
            out.push(' ');
        }
    }
}

// An open container: its next member and its depth; `sorted` holds an object's entries under --sort-keys.
struct Open<'a> {
    v: &'a Value,
    sorted: Option<Vec<&'a (Rc<String>, Value)>>,
    next: usize,
    depth: usize,
}

/// Serializes like jq's jv_dump_term, but with no depth limit (jq skips past 256).
pub fn dump(v: &Value, style: &Style, out: &mut String) {
    let _ = dump_core::<std::io::Sink>(v, style, out, None);
}

/// `dump`, writing `out` through to `w` whenever it grows past a block, so big values never sit whole in memory.
pub fn dump_to<W: std::io::Write>(v: &Value, style: &Style, out: &mut String, w: &mut W) -> std::io::Result<()> {
    dump_core(v, style, out, Some(w))
}

fn dump_core<W: std::io::Write>(v: &Value, style: &Style, out: &mut String, mut sink: Option<&mut W>) -> std::io::Result<()> {
    let pretty = style.pretty;
    let mut stack: Vec<Open> = Vec::new();
    let mut cur: Option<(&Value, usize)> = Some((v, 0));
    loop {
        if let Some((x, depth)) = cur.take() {
            let color = style.colors.as_ref().map(|c| c.by_kind[color_index(x)].as_str());
            if let Some(c) = color {
                out.push_str(c);
            }
            let mut opened = false;
            match x {
                Value::Null => out.push_str("null"),
                Value::False => out.push_str("false"),
                Value::True => out.push_str("true"),
                Value::Num(_) | Value::Lit(_) | Value::Short(..) | Value::Dec(..) => match &style.colors {
                    // jq prints NaN by dumping null, colors and all, inside the number's color.
                    Some(c) if x.as_f64().map(|n| n.is_nan()).unwrap_or(false) => {
                        out.push_str(&c.by_kind[color_index(&Value::Null)]);
                        out.push_str("null");
                        out.push_str(COLRESET);
                    }
                    _ => dump_number(x, out),
                },
                Value::Str(s) => dump_string(s, style.ascii, out),
                Value::Tiny(..) => dump_string(x.as_str().unwrap_or(""), style.ascii, out),
                // JSON has no byte strings, so bytes print as the text they decode to.
                Value::Bytes(b) => dump_bytes(b, style.ascii, out),
                Value::Arr(a) => {
                    if a.is_empty() {
                        out.push_str("[]");
                    } else {
                        out.push('[');
                        stack.push(Open { v: x, sorted: None, next: 0, depth });
                        opened = true;
                    }
                }
                Value::Obj(m) => {
                    if m.len() == 0 {
                        out.push_str("{}");
                    } else {
                        out.push('{');
                        let sorted = if style.sort_keys {
                            let mut e: Vec<&(Rc<String>, Value)> = m.entries().iter().collect();
                            e.sort_by(|p, q| p.0.as_str().cmp(q.0.as_str()));
                            Some(e)
                        } else {
                            None
                        };
                        stack.push(Open { v: x, sorted, next: 0, depth });
                        opened = true;
                    }
                }
            }
            if !opened && color.is_some() {
                out.push_str(COLRESET);
            }
        }
        if let Some(w) = sink.as_mut() {
            if out.len() >= 1 << 16 {
                w.write_all(out.as_bytes())?;
                out.clear();
            }
        }
        let top = match stack.last_mut() {
            Some(t) => t,
            None => break,
        };
        let (x, depth, i) = (top.v, top.depth, top.next);
        let color = style.colors.as_ref().map(|c| c.by_kind[color_index(x)].as_str());
        let member: Option<(Option<&str>, &Value)> = match x {
            Value::Arr(a) if i < a.len() => Some((None, &a[i])),
            Value::Obj(m) if i < m.len() => {
                let e = match &top.sorted {
                    Some(sorted) => sorted[i],
                    None => &m.entries()[i],
                };
                Some((Some(e.0.as_str()), &e.1))
            }
            _ => None,
        };
        let (key, val) = match member {
            Some(kv) => kv,
            None => {
                stack.pop();
                if pretty {
                    out.push('\n');
                    indent(style, depth, out);
                }
                if let Some(c) = color {
                    out.push_str(c);
                }
                out.push(if matches!(x, Value::Arr(_)) { ']' } else { '}' });
                if color.is_some() {
                    out.push_str(COLRESET);
                }
                continue;
            }
        };
        top.next += 1;
        if i > 0 {
            if let Some(c) = color {
                out.push_str(c);
            }
            out.push(',');
        }
        if color.is_some() {
            out.push_str(COLRESET);
        }
        if pretty {
            out.push('\n');
            indent(style, depth + 1, out);
        }
        if let Some(k) = key {
            let colors = style.colors.as_ref();
            if let Some(c) = colors {
                out.push_str(&c.field);
            }
            dump_string(k, style.ascii, out);
            if let Some(c) = color {
                out.push_str(COLRESET);
                out.push_str(c);
            }
            out.push(':');
            if color.is_some() {
                out.push_str(COLRESET);
            }
            if pretty {
                out.push(' ');
            }
        }
        cur = Some((val, depth + 1));
    }
    Ok(())
}

/// Compact JSON text, as `tojson` gives.
pub fn to_json(v: &Value) -> String {
    let mut s = String::with_capacity(64);
    dump(v, &Style::compact(), &mut s);
    s
}

/// jq's jv_dump_string_trunc: compact JSON cut to `size - 1` bytes, ending in "...".
pub fn to_json_trunc(v: &Value, size: usize) -> String {
    let s = to_json(v);
    if s.len() > size - 1 && size >= 4 {
        let mut cut = size - 4;
        while cut > 0 && !s.is_char_boundary(cut) {
            cut -= 1;
        }
        let mut t = s[..cut].to_string();
        t.push_str("...");
        t
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn integer_fast_path_matches_format_f64() {
        let mut x: u64 = 88172645463325252;
        let mut i = 0;
        while i < 200000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let digits = (x % 16) as u32;
            let v = (x >> 8) % 10u64.pow(digits);
            for f in [v as f64, -(v as f64), (v as f64) * 10.0, 999999999999999.0, 1e15 - 1.0] {
                let mut s = String::new();
                super::push_f64(f, &mut s);
                assert_eq!(s, crate::num::format_f64(f));
            }
            i += 1;
        }
    }

    #[test]
    fn newline_search_matches_bytewise() {
        let mut seed: u64 = 3;
        for _ in 0..20000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let len = (seed >> 58) as usize;
            let mut b = Vec::new();
            for k in 0..len {
                let r = seed.rotate_left(k as u32 * 7);
                b.push(if r % 13 == 0 { b'\n' } else { (r % 251) as u8 });
            }
            assert_eq!(super::first_newline(&b), b.iter().position(|c| *c == b'\n'));
            assert_eq!(super::last_newline(&b), b.iter().rposition(|c| *c == b'\n'));
        }
    }
}
