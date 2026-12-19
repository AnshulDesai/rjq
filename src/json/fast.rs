//! Fast path: whole values parsed straight from the buffer, resumed when cut off by its end.
//! Anything the jq-exact scanner might report differently goes back to it from the value's start.

use super::{decode_string, replace_bad, Parser, MAX_DEPTH};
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

    fn skip_ws(&self, mut i: usize) -> usize {
        while i < self.buf.len() && is_ws(self.buf[i]) {
            i += 1;
        }
        i
    }

    // A string the fast path can't take is cut off if its closing quote isn't here yet.
    fn bad_string(&self, q: usize) -> Stop {
        let mut j = q + 1;
        while j < self.buf.len() {
            match self.buf[j] {
                b'"' => return Stop::Fallback,
                b'\\' => j += 2,
                _ => j += 1,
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
        let mut j = s;
        let mut esc = false;
        while j < b.len() {
            let c = b[j];
            if c == b'"' {
                break;
            }
            if c == b'\\' {
                esc = true;
                j += 2;
                continue;
            }
            if c < 0x20 {
                return None;
            }
            j += 1;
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

    // Consumes buf[pos..i], keeping jq's line and column counts.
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
