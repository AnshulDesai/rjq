//! Fast path: whole values parsed straight from the buffer, resumed when cut off by its end.
//! Anything the jq-exact scanner might report differently goes back to it from the value's start.

use super::{decode_string, replace_bad, utf8_lossy, Parser, MAX_DEPTH};
use crate::num;
use crate::value::{Map, Value};
use std::rc::Rc;

pub enum Fast {
    Done(Value),
    NeedMore,
    Fallback,
}

// Open containers keep their members in `Scratch` from these offsets, so each is allocated once at its exact size.
enum Frame {
    Arr(usize),
    Obj(usize, Option<Rc<String>>),
}

/// Members of the containers the fast path has open, innermost last.
#[derive(Default)]
pub struct Scratch {
    vals: Vec<Value>,
    ents: Vec<(Rc<String>, Value)>,
    frames: Vec<Frame>,
}

#[derive(Clone, Copy)]
enum Phase {
    /// A value starts here.
    Value,
    /// Just after `[`: a value or `]`.
    ArrStart,
    /// Just after `{`: a key or `}`.
    ObjStart,
    /// A key and its colon.
    Key,
    /// After a value: a separator or a closing bracket, or the end of a top-level value.
    After,
}

/// A value the fast path has partly read: open containers, what comes next, and where, from `pos`.
pub struct Resume {
    stack: Vec<Frame>,
    phase: Phase,
    at: usize,
    top: Option<Value>,
}

/// How far a cut token is scanned: where scanning goes on (from `pos`), in which part, and a key's closing quote.
#[derive(Clone, Copy)]
pub struct Scan {
    at: usize,
    part: Part,
    flags: u8,
    close: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Space,
    Text,
    Literal,
    /// White space after a key.
    AfterKey,
}

const ESC: u8 = 1;
const CTRL: u8 = 2;
const BAD: u8 = 4;

enum Stop {
    Cut,
    Fallback,
}

/// Shares the Rc of recently seen object keys, so repeated keys cost no allocation.
pub struct KeyCache {
    slots: Vec<Option<Rc<String>>>,
}

impl KeyCache {
    pub fn new() -> KeyCache {
        KeyCache { slots: vec![None; 512] }
    }

    /// A cache that holds nothing until swapped for a real one.
    pub fn empty() -> KeyCache {
        KeyCache { slots: Vec::new() }
    }

    fn get(&mut self, b: &[u8]) -> Option<Rc<String>> {
        if b.len() > 32 || self.slots.is_empty() {
            return None;
        }
        let mut h: u32 = 2166136261;
        for c in b {
            h = (h ^ *c as u32).wrapping_mul(16777619);
        }
        let slot = (h as usize) & 511;
        if let Some(k) = &self.slots[slot] {
            if k.as_bytes() == b {
                return Some(k.clone());
            }
        }
        let k = Rc::new(std::str::from_utf8(b).ok()?.to_string());
        self.slots[slot] = Some(k.clone());
        Some(k)
    }
}

fn is_ws(c: u8) -> bool {
    c == b' ' || c == b'\t' || c == b'\n' || c == b'\r'
}

fn is_literal_byte(c: u8) -> bool {
    !matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'[' | b',' | b']' | b'{' | b':' | b'}')
}

impl Parser {
    pub(super) fn fast(&mut self) -> Fast {
        let mut sc = std::mem::take(&mut self.scratch);
        if self.resume.is_none() {
            sc.vals.clear();
            sc.ents.clear();
        }
        let r = self.fast_in(&mut sc);
        if matches!(r, Fast::Fallback) {
            sc.vals.clear();
            sc.ents.clear();
        }
        self.scratch = sc;
        r
    }

    fn fast_in(&mut self, sc: &mut Scratch) -> Fast {
        let (mut stack, mut phase, mut i, mut top) = match self.resume.take() {
            Some(r) => (r.stack, r.phase, self.pos + r.at, r.top),
            None => {
                let i = self.skip_ws(self.pos);
                if i >= self.buf.len() {
                    return Fast::Fallback;
                }
                (std::mem::take(&mut sc.frames), Phase::Value, i, None)
            }
        };
        let len = self.buf.len();
        loop {
            let mark = i;
            let stop = match phase {
                Phase::Value => {
                    i = self.skip_ws(i);
                    if i >= len {
                        Some(Stop::Cut)
                    } else {
                        match self.buf[i] {
                            b'"' => match self.fast_string(i) {
                                Some((v, end)) => {
                                    if stack.is_empty() {
                                        self.pass_text(i, end);
                                    }
                                    i = end;
                                    top = attach(&mut stack, sc, v);
                                    phase = Phase::After;
                                    None
                                }
                                None => Some(self.bad_string(i)),
                            },
                            b'[' | b'{' if stack.len() >= MAX_DEPTH => Some(Stop::Fallback),
                            b'[' => {
                                stack.push(Frame::Arr(sc.vals.len()));
                                i += 1;
                                phase = Phase::ArrStart;
                                None
                            }
                            b'{' => {
                                stack.push(Frame::Obj(sc.ents.len(), None));
                                i += 1;
                                phase = Phase::ObjStart;
                                None
                            }
                            _ => {
                                let s = i;
                                // A plain number is read as it is found; other literals are found first.
                                let mut dec = None;
                                match num::scan_dec_at(&self.buf, s) {
                                    Some((d, e)) if e < len && !is_literal_byte(self.buf[e]) => {
                                        dec = Some(d);
                                        i = e;
                                    }
                                    _ => {
                                        while i < len && is_literal_byte(self.buf[i]) {
                                            i += 1;
                                        }
                                    }
                                }
                                // A literal at the end of the buffer may go on in the next block, and jq
                                // ends a top-level one at the next byte, which must be here and be white space.
                                let at_top = stack.is_empty();
                                if i >= len && !self.eof {
                                    Some(Stop::Cut)
                                } else if at_top && i < len && !is_ws(self.buf[i]) {
                                    Some(Stop::Fallback)
                                } else {
                                    let v = match dec {
                                        Some(d) => Some(Value::dec(d, self.short_id())),
                                        None => self.fast_literal(s, i),
                                    };
                                    match v {
                                        Some(v) => {
                                            if at_top && i < len {
                                                i += 1;
                                            }
                                            top = attach(&mut stack, sc, v);
                                            phase = Phase::After;
                                            None
                                        }
                                        None => Some(Stop::Fallback),
                                    }
                                }
                            }
                        }
                    }
                }
                Phase::ArrStart => {
                    i = self.skip_ws(i);
                    if i >= len {
                        Some(Stop::Cut)
                    } else if self.buf[i] == b']' {
                        i += 1;
                        stack.pop();
                        top = attach(&mut stack, sc, Value::arr(Vec::new()));
                        phase = Phase::After;
                        None
                    } else {
                        phase = Phase::Value;
                        None
                    }
                }
                Phase::ObjStart => {
                    i = self.skip_ws(i);
                    if i >= len {
                        Some(Stop::Cut)
                    } else if self.buf[i] == b'}' {
                        i += 1;
                        stack.pop();
                        top = attach(&mut stack, sc, Value::obj(Map::new()));
                        phase = Phase::After;
                        None
                    } else {
                        phase = Phase::Key;
                        None
                    }
                }
                Phase::Key => match self.fast_key(i, &mut stack) {
                    Ok(next) => {
                        i = next;
                        phase = Phase::Value;
                        None
                    }
                    Err(s) => Some(s),
                },
                Phase::After => {
                    if stack.is_empty() {
                        let v = top.take().unwrap_or(Value::Null);
                        self.last_ws = i > 0 && is_ws(self.buf[i - 1]);
                        self.advance(i);
                        sc.frames = stack;
                        return Fast::Done(v);
                    }
                    i = self.skip_ws(i);
                    if i >= len {
                        Some(Stop::Cut)
                    } else {
                        let c = self.buf[i];
                        let is_arr = matches!(stack.last(), Some(Frame::Arr(_)));
                        match (is_arr, c) {
                            (true, b',') => {
                                i += 1;
                                phase = Phase::Value;
                                None
                            }
                            (false, b',') => {
                                i += 1;
                                phase = Phase::Key;
                                None
                            }
                            (true, b']') | (false, b'}') => {
                                i += 1;
                                let v = match stack.pop() {
                                    Some(Frame::Arr(start)) => Value::arr(take_from(&mut sc.vals, start, stack.is_empty())),
                                    Some(Frame::Obj(start, _)) => {
                                        let mut m = Map::with_capacity(sc.ents.len() - start);
                                        for (k, v) in sc.ents.drain(start..) {
                                            m.insert(k, v);
                                        }
                                        Value::obj(m)
                                    }
                                    None => Value::Null,
                                };
                                top = attach(&mut stack, sc, v);
                                None
                            }
                            _ => Some(Stop::Fallback),
                        }
                    }
                }
            };
            match stop {
                None => {}
                Some(Stop::Cut) if !self.eof => {
                    self.resume = Some(Resume { stack, phase, at: mark - self.pos, top });
                    return Fast::NeedMore;
                }
                Some(_) => return Fast::Fallback,
            }
        }
    }

    /// Whether the value being read is cut by the end of the input so far and can't go on without more.
    #[inline(never)]
    pub fn waiting(&mut self) -> bool {
        if self.eof || self.dead {
            return false;
        }
        let r = match self.resume.take() {
            Some(r) => r,
            None => return false,
        };
        let mut sc = std::mem::take(&mut self.scratch);
        let w = self.resume_in(r, &mut sc);
        self.scratch = sc;
        w
    }

    // Scans only what is new; a string or key found whole is read here, so the main loop goes on past it.
    fn resume_in(&mut self, mut r: Resume, sc: &mut Scratch) -> bool {
        let from = match self.cut.take() {
            Some(s) => s,
            None => Scan { at: r.at, part: Part::Space, flags: 0, close: 0 },
        };
        let key = matches!(r.phase, Phase::Key);
        let (cut, mut s) = if self.in_text { self.text_on(from) } else { self.scan_on(from, key) };
        if cut {
            if !self.in_text && !key && r.stack.is_empty() && matches!(r.phase, Phase::Value) && s.part == Part::Text {
                // Consumes the white space and quote of a long top-level string, so its body leads the buffer.
                let open = self.skip_ws(self.pos + r.at);
                self.last_ws = false;
                self.advance(open + 1);
                // text_on reads the body again from its start, decoding as it goes.
                s = Scan { at: 0, part: Part::Text, flags: 0, close: 0 };
                r.at = 0;
                self.in_text = true;
            }
            self.cut = Some(s);
            self.resume = Some(r);
            return true;
        }
        if self.in_text {
            self.in_text = false;
            let end = self.pos + s.at;
            let out = std::mem::take(&mut self.text_out);
            let v = if s.flags & (CTRL | BAD) != 0 {
                None
            } else if s.flags & ESC != 0 {
                let mut out = out;
                out.truncate(self.text_len);
                self.pass_body(end + 1);
                Some(utf8_lossy(out))
            } else if s.flags == 0 && 2 * (end - self.pos) > self.buf.len() {
                Some(utf8_lossy(self.take_body(end)))
            } else {
                match self.text_of(self.pos, end, s.flags) {
                    Some(t) => {
                        self.pass_body(end + 1);
                        Some(t)
                    }
                    None => None,
                }
            };
            match v {
                Some(t) => {
                    r.top = Some(Value::string(t));
                    r.phase = Phase::After;
                    r.at = 0;
                    self.resume = Some(r);
                }
                // The jq-exact scanner goes on inside the string, to report what is wrong with it.
                None => self.st = super::State::Str,
            }
            return false;
        }
        if s.flags & CTRL == 0 && (s.part == Part::Text || s.part == Part::AfterKey) {
            self.read_cut(&mut r, sc, s, key);
        }
        self.resume = Some(r);
        false
    }

    // Reads the string or key the scan `s` found whole, and moves `r` past it.
    fn read_cut(&mut self, r: &mut Resume, sc: &mut Scratch, s: Scan, key: bool) {
        let open = self.skip_ws(self.pos + r.at);
        let end = self.pos + s.at;
        if key {
            if self.buf[end] != b':' {
                return;
            }
            if let Some(text) = self.text_of(open + 1, self.pos + s.close, s.flags) {
                if let Some(Frame::Obj(_, slot)) = r.stack.last_mut() {
                    *slot = Some(Rc::new(text));
                }
                r.phase = Phase::Value;
                r.at = end + 1 - self.pos;
            }
            return;
        }
        if !matches!(r.phase, Phase::Value) {
            return;
        }
        if r.stack.is_empty() && s.flags == 0 && 2 * (end - open) > self.buf.len() {
            // take_text consumes the string, so the main loop only hands the value out.
            let v = Value::string(utf8_lossy(self.take_text(open + 1, end)));
            r.top = Some(v);
            r.phase = Phase::After;
            r.at = 0;
            return;
        }
        if let Some(t) = self.text_of(open + 1, end, s.flags) {
            if r.stack.is_empty() {
                self.pass_text(open, end + 1);
            }
            r.top = attach(&mut r.stack, sc, Value::string(t));
            r.phase = Phase::After;
            r.at = end + 1 - self.pos;
        }
    }

    // Consumes up to the string buf[open..end], quotes included, without scanning it: it holds no byte below 0x20.
    fn pass_text(&mut self, open: usize, end: usize) {
        self.advance(open);
        self.pass_body(end);
    }

    // Consumes buf[pos..end], which holds no byte below 0x20.
    fn pass_body(&mut self, end: usize) {
        self.column += (end - self.pos) as i64;
        if self.counted == self.pos {
            self.counted = end;
        }
        self.pos = end;
    }

    // Ends the top-level string whose quote is consumed and whose body is buf[pos..q], giving its bytes without a copy.
    fn take_body(&mut self, q: usize) -> Vec<u8> {
        let s = self.pos;
        self.pass_body(q + 1);
        self.drop_front(q);
        let rest = self.buf[q..].to_vec();
        let mut body = std::mem::replace(&mut self.buf, rest);
        body.truncate(q);
        if s > 0 {
            body.drain(..s);
        }
        body
    }

    // The text of the string body buf[s..q]; `None` if an escape is bad.
    fn text_of(&self, s: usize, q: usize, flags: u8) -> Option<String> {
        let body = &self.buf[s..q];
        if flags & ESC != 0 {
            return decode_string(body).ok();
        }
        Some(match std::str::from_utf8(body) {
            Ok(t) => t.to_string(),
            Err(_) => replace_bad(body),
        })
    }

    // Goes on with the body of the in_text string from `s`, decoding it once an escape shows up.
    fn text_on(&mut self, s: Scan) -> (bool, Scan) {
        if s.flags & (CTRL | BAD) != 0 {
            return self.scan_on(s, false);
        }
        let len = self.buf.len();
        let mut from = self.pos + s.at;
        let mut flags = s.flags;
        if flags & ESC == 0 {
            let at = self.base + from as u64;
            if self.plain.0 <= at && at < self.plain.1 {
                from = (self.plain.1 - self.base) as usize;
            }
            from = super::text_stop(&self.buf, from);
            if from >= len || self.buf[from] != b'\\' {
                let ended = from < len && self.buf[from] == b'"';
                if from < len && !ended {
                    return self.scan_on(Scan { at: from - self.pos, part: Part::Text, flags: flags | CTRL, close: 0 }, false);
                }
                return (!ended, Scan { at: from - self.pos, part: Part::Text, flags, close: 0 });
            }
            flags |= ESC;
            self.text_out = self.buf[self.pos..from].to_vec();
            self.text_len = from - self.pos;
        }
        // A block at a time, so text_out runs at most a block ahead of what it holds.
        let mut i = from;
        let mut run = super::Run::End;
        while i < len {
            let stop = len.min(i + (1 << 16));
            let room = self.text_len + (stop - i);
            if self.text_out.len() < room {
                self.text_out.resize(room, 0);
            }
            let (ni, o, r) = super::decode_run(&self.buf[..stop], i, &mut self.text_out, self.text_len, false);
            self.text_len = o;
            let stuck = ni == i;
            i = ni;
            run = r;
            if !matches!(run, super::Run::End) || stop == len || stuck {
                break;
            }
        }
        let at = i - self.pos;
        match run {
            super::Run::End => (true, Scan { at, part: Part::Text, flags, close: 0 }),
            super::Run::Quote => (false, Scan { at, part: Part::Text, flags, close: 0 }),
            super::Run::Ctrl => self.scan_on(Scan { at, part: Part::Text, flags: flags | CTRL, close: 0 }, false),
            super::Run::Bad(_) => self.scan_on(Scan { at, part: Part::Text, flags: flags | BAD, close: 0 }, false),
        }
    }

    // Scans on from `s`: true and where it stops if the buffer ends first, else false and the byte that ends it.
    fn scan_on(&self, s: Scan, key: bool) -> (bool, Scan) {
        let b = &self.buf;
        let len = b.len();
        let mut j = self.pos + s.at;
        let mut part = s.part;
        let mut flags = s.flags;
        let mut close = s.close;
        while j < len {
            match part {
                Part::Space | Part::AfterKey => {
                    j = self.skip_ws(j);
                    if j >= len {
                        break;
                    }
                    let c = b[j];
                    if part == Part::AfterKey || !(c == b'"' || (!key && is_literal_byte(c))) {
                        return (false, Scan { at: j - self.pos, part, flags, close });
                    }
                    part = if c == b'"' { Part::Text } else { Part::Literal };
                    j += 1;
                }
                Part::Text => {
                    j = super::text_stop(b, j);
                    if j >= len {
                        break;
                    }
                    let c = b[j];
                    if c == b'"' {
                        if !key {
                            return (false, Scan { at: j - self.pos, part, flags, close: 0 });
                        }
                        part = Part::AfterKey;
                        close = j - self.pos;
                        j += 1;
                    } else if c == b'\\' {
                        flags |= ESC;
                        j += 2;
                    } else {
                        flags |= CTRL;
                        j += 1;
                    }
                }
                Part::Literal => {
                    while j < len && is_literal_byte(b[j]) {
                        j += 1;
                    }
                    if j < len {
                        return (false, Scan { at: j - self.pos, part, flags, close });
                    }
                }
            }
        }
        (true, Scan { at: j - self.pos, part, flags, close })
    }

    // Ends the top-level string whose body is buf[s..q] and gives its bytes without a copy.
    fn take_text(&mut self, s: usize, q: usize) -> Vec<u8> {
        self.last_ws = false;
        self.pass_text(s - 1, q + 1);
        self.drop_front(q);
        let rest = self.buf[q..].to_vec();
        let mut body = std::mem::replace(&mut self.buf, rest);
        body.truncate(q);
        body.drain(..s);
        body
    }

    fn skip_ws(&self, mut i: usize) -> usize {
        while i < self.buf.len() && is_ws(self.buf[i]) {
            i += 1;
        }
        i
    }

    // A string the fast path can't take is cut off if its closing quote isn't here yet.
    fn bad_string(&self, q: usize) -> Stop {
        let mut j = super::text_stop(&self.buf, q + 1);
        while j < self.buf.len() {
            match self.buf[j] {
                b'"' => return Stop::Fallback,
                b'\\' => j = super::text_stop(&self.buf, j + 2),
                _ => j = super::text_stop(&self.buf, j + 1),
            }
        }
        Stop::Cut
    }

    // Reads `"key":` from i (white space first), returning where its value starts.
    fn fast_key(&mut self, i: usize, stack: &mut Vec<Frame>) -> Result<usize, Stop> {
        let len = self.buf.len();
        let mut i = self.skip_ws(i);
        if i >= len {
            return Err(Stop::Cut);
        }
        if self.buf[i] != b'"' {
            return Err(Stop::Fallback);
        }
        let s = i + 1;
        let mut j = s;
        while j < len && self.buf[j] != b'"' && self.buf[j] != b'\\' && self.buf[j] >= 0x20 {
            j += 1;
        }
        let cached = if j < len && self.buf[j] == b'"' { self.keys.get(&self.buf[s..j]) } else { None };
        let key = match cached {
            Some(k) => {
                i = j + 1;
                k
            }
            None => match self.fast_text(i) {
                Some((k, end)) => {
                    i = end;
                    Rc::new(k)
                }
                None => return Err(self.bad_string(i)),
            },
        };
        i = self.skip_ws(i);
        if i >= len {
            return Err(Stop::Cut);
        }
        if self.buf[i] != b':' {
            return Err(Stop::Fallback);
        }
        if let Some(Frame::Obj(_, slot)) = stack.last_mut() {
            *slot = Some(key);
        }
        Ok(i + 1)
    }

    // A string whose opening quote is at q: its value and the index after the closing quote.
    fn fast_string(&self, q: usize) -> Option<(Value, usize)> {
        let (text, end) = self.fast_text(q)?;
        Some((Value::string(text), end))
    }

    fn fast_text(&self, q: usize) -> Option<(String, usize)> {
        let b = &self.buf;
        let s = q + 1;
        let mut j = super::text_stop(b, s);
        let mut esc = false;
        while j < b.len() {
            let c = b[j];
            if c == b'"' {
                break;
            }
            if c != b'\\' {
                return None;
            }
            esc = true;
            j = super::text_stop(b, j + 2);
        }
        if j >= b.len() {
            return None;
        }
        let text = if esc {
            decode_string(&b[s..j]).ok()?
        } else {
            match std::str::from_utf8(&b[s..j]) {
                Ok(t) => t.to_string(),
                Err(_) => replace_bad(&b[s..j]),
            }
        };
        Some((text, j + 1))
    }

    fn fast_literal(&mut self, s: usize, e: usize) -> Option<Value> {
        let t = &self.buf[s..e];
        match t {
            b"true" => return Some(Value::True),
            b"false" => return Some(Value::False),
            b"null" => return Some(Value::Null),
            _ => {}
        }
        let c = *t.first()?;
        if !(c == b'-' || c.is_ascii_digit()) {
            return None;
        }
        if let Some(d) = num::scan_dec(t) {
            return Some(Value::dec(d, self.short_id()));
        }
        let n = num::scan_number(t, self.strict)?;
        Some(self.number(n))
    }

    // Consumes buf[pos..i], keeping jq's line and column counts; inlined so the per-value path pays no call.
    #[inline(always)]
    fn advance(&mut self, i: usize) {
        let span = &self.buf[self.pos..i];
        let nl = match super::last_newline(span) {
            Some(k) => {
                let nl = super::count_newlines(span);
                self.line += nl as i64;
                self.column = (span.len() - k - 1) as i64;
                if self.counted == self.pos {
                    self.counted_line_start = Some(self.base + (self.pos + k) as u64 + 1);
                }
                nl
            }
            None => {
                self.column += span.len() as i64;
                0
            }
        };
        if self.counted == self.pos {
            self.counted = i;
            self.counted_nl += nl as u64;
        }
        self.pos = i;
    }

    /// jq's input_line_number: newline-ended fgets chunks read in this file (from `file_start`, after
    /// `file_nl` newlines) up to the one holding the last byte parsed, which fed data always holds whole.
    pub fn chunk_line(&self, file_start: u64, file_nl: u64) -> u64 {
        if self.pos == 0 {
            return self.base_nl.saturating_sub(file_nl);
        }
        let last = self.pos - 1;
        let before = &self.buf[..=last];
        let nl = self.base_nl + super::count_newlines(before) as u64 - file_nl;
        if self.buf[last] == b'\n' {
            return nl;
        }
        let line_start = match super::last_newline(before) {
            Some(k) => self.base + k as u64 + 1,
            None => self.base_line_start,
        }
        .max(file_start);
        let abs_last = self.base + last as u64;
        let chunk_end = line_start + (abs_last - line_start) / 4095 * 4095 + 4095;
        let mut k = last + 1;
        while k < self.buf.len() && self.base + (k as u64) < chunk_end {
            if self.buf[k] == b'\n' {
                return nl + 1;
            }
            k += 1;
        }
        nl
    }

    /// Absolute offset of the next byte to parse.
    pub fn consumed(&self) -> u64 {
        self.base + self.pos as u64
    }

    /// Absolute offset where fed data ends, and the newlines in it.
    pub fn fed(&self) -> (u64, u64) {
        (self.base + self.buf.len() as u64, self.base_nl + super::count_newlines(&self.buf) as u64)
    }
}

// Adds a finished value to the open container, or returns it when it is the whole value.
fn attach(stack: &mut Vec<Frame>, sc: &mut Scratch, v: Value) -> Option<Value> {
    match stack.last_mut() {
        Some(Frame::Arr(_)) => {
            sc.vals.push(v);
            None
        }
        Some(Frame::Obj(_, key)) => {
            if let Some(k) = key.take() {
                sc.ents.push((k, v));
            }
            None
        }
        None => Some(v),
    }
}

// The members from `start` on; the outermost array takes the buffer itself rather than a copy.
fn take_from(vals: &mut Vec<Value>, start: usize, outermost: bool) -> Vec<Value> {
    if outermost {
        std::mem::take(vals)
    } else {
        vals.split_off(start)
    }
}
