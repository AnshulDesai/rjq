//! Reads program inputs the way jq's util.c does: all files form one stream, fed line by line.

use crate::builtins::InputSource;
use crate::json::{Parsed, Parser};
use crate::value::Value;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};

enum Reader {
    Stdin(BufReader<std::io::Stdin>),
    File(BufReader<File>),
}

impl Reader {
    fn read_line(&mut self, buf: &mut Vec<u8>) -> std::io::Result<usize> {
        match self {
            Reader::Stdin(r) => fgets(r, buf),
            Reader::File(r) => fgets(r, buf),
        }
    }

    // Appends the rest of the input.
    fn read_rest(&mut self, buf: &mut Vec<u8>) -> std::io::Result<usize> {
        match self {
            Reader::Stdin(r) => r.read_to_end(buf),
            Reader::File(r) => {
                // Room for the whole file up front, so the buffer is never copied as it grows.
                if let Ok(m) = r.get_ref().metadata() {
                    buf.reserve(m.len() as usize + 1);
                }
                r.read_to_end(buf)
            }
        }
    }

    // Appends up to one block of input.
    fn read_block(&mut self, buf: &mut Vec<u8>) -> std::io::Result<usize> {
        self.read_up_to(buf, BLOCK)
    }

    // Appends up to n bytes of input with one read.
    fn read_up_to(&mut self, buf: &mut Vec<u8>, n: usize) -> std::io::Result<usize> {
        let old = buf.len();
        buf.resize(old + n, 0);
        let r = loop {
            let r = match self {
                Reader::Stdin(r) => r.read(&mut buf[old..]),
                Reader::File(r) => r.read(&mut buf[old..]),
            };
            match r {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                other => break other,
            }
        };
        buf.truncate(old + *r.as_ref().unwrap_or(&0));
        r
    }
}

// Where the last whole fgets chunk in `b` ends: chunks end after a newline or 4095 bytes. The chunk
// holding the last newline ends right after it, and only full 4095-byte chunks can follow.
fn chunk_boundary(b: &[u8]) -> usize {
    let start = match crate::json::last_newline(b) {
        Some(k) => k + 1,
        None => 0,
    };
    start + (b.len() - start) / CHUNK * CHUNK
}

// jq reads with fgets into 4096 bytes: through a newline or 4095 bytes. A --stream-errors parse
// error drops the rest of the current chunk, so chunks must end where jq's do.
const CHUNK: usize = 4095;

fn fgets<R: BufRead>(r: &mut R, buf: &mut Vec<u8>) -> std::io::Result<usize> {
    while buf.len() < CHUNK {
        let avail = match r.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if avail.is_empty() {
            break;
        }
        let room = CHUNK - buf.len();
        let take = avail.len().min(room);
        let (n, done) = match avail[..take].iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (take, false),
        };
        buf.extend_from_slice(&avail[..n]);
        r.consume(n);
        if done {
            break;
        }
    }
    Ok(buf.len())
}

pub struct Inputs {
    files: Vec<String>,
    next_file: usize,
    cur: Option<Reader>,
    filename: Option<String>,
    line: u64,
    parser: Option<Parser>,
    raw: bool,
    slurp: bool,
    slurped: bool,
    // Kept across calls so a skipped --seq parse error doesn't drop slurped values.
    acc: Vec<Value>,
    pub failures: u32,
    // Read errors met while looking ahead, counted once the next input is asked for.
    deferred: u32,
    eof: bool,
    // Block mode feeds the parser 64 KiB at a time, cut where jq's fgets chunks end, and works out
    // line numbers when asked. --stream-errors needs real chunks, since an error drops the rest of one.
    block: bool,
    pending: Vec<u8>,
    new_file: bool,
    /// Where each file starts in the fed data: offset, newlines before it, and name.
    files_at: Vec<(u64, u64, String)>,
}

const BLOCK: usize = 1 << 16;
// How much a long token reads at a time.
const LONG: usize = 1 << 20;

impl Inputs {
    pub fn new(files: Vec<String>, raw: bool, slurp: bool, stream: bool, seq: bool, stream_errors: bool, strict: bool) -> Inputs {
        let mut parser = if raw { None } else { Some(Parser::new(stream, seq, stream_errors)) };
        if let Some(p) = parser.as_mut() {
            p.strict = strict;
        }
        let block = !raw && !stream_errors;
        Inputs {
            files,
            next_file: 0,
            cur: None,
            filename: None,
            line: 0,
            parser,
            raw,
            slurp,
            slurped: false,
            acc: Vec::new(),
            failures: 0,
            deferred: 0,
            eof: false,
            block,
            pending: Vec::new(),
            new_file: false,
            files_at: Vec::new(),
        }
    }

    fn open_next(&mut self) -> bool {
        while self.cur.is_none() {
            if self.next_file >= self.files.len() {
                return false;
            }
            let f = self.files[self.next_file].clone();
            self.next_file += 1;
            self.line = 0;
            self.new_file = true;
            if f == "-" {
                self.cur = Some(Reader::Stdin(BufReader::with_capacity(BLOCK, std::io::stdin())));
                self.filename = Some("<stdin>".to_string());
            } else {
                self.filename = Some(f.clone());
                match File::open(&f) {
                    Ok(file) => self.cur = Some(Reader::File(BufReader::with_capacity(BLOCK, file))),
                    Err(e) => {
                        eprintln!("jq: error: Could not open {}: {}", f, os_error_text(&e));
                        self.failures += 1;
                    }
                }
            }
        }
        true
    }

    /// Reads until `pending` starts with a run of whole fgets chunks from the current file, and gives
    /// where that run ends; `None` at the end of all input.
    fn read_block(&mut self) -> Option<usize> {
        loop {
            if self.cur.is_none() && !self.open_next() {
                return None;
            }
            let r = match self.cur.as_mut() {
                Some(r) => r.read_block(&mut self.pending),
                None => continue,
            };
            match r {
                Ok(0) => {
                    // End of file ends a chunk; the next file starts a new one.
                    self.cur = None;
                    if !self.pending.is_empty() {
                        return Some(self.pending.len());
                    }
                }
                Ok(_) => {
                    let end = chunk_boundary(&self.pending);
                    if end > 0 {
                        return Some(end);
                    }
                }
                Err(e) => {
                    eprintln!("jq: error: {}", os_error_text(&e));
                    self.failures += 1;
                    self.cur = None;
                    if !self.pending.is_empty() {
                        return Some(self.pending.len());
                    }
                }
            }
        }
    }

    // The file holding the last byte parsed, with its start and newline count.
    fn current_file(&self) -> Option<&(u64, u64, String)> {
        let p = self.parser.as_ref()?;
        let at = p.consumed().saturating_sub(1);
        self.files_at.iter().rev().find(|f| f.0 <= at)
    }

    fn line_now(&self) -> u64 {
        if !self.block {
            return self.line;
        }
        match (self.parser.as_ref(), self.current_file()) {
            (Some(p), Some(f)) => p.chunk_line(f.0, f.1),
            _ => 0,
        }
    }

    fn filename_now(&self) -> Option<&str> {
        if self.block {
            if let Some(f) = self.current_file() {
                return Some(&f.2);
            }
        }
        self.filename.as_deref()
    }

    /// Opens the next raw input file unless one is open; false at the end of all input.
    fn open_raw(&mut self) -> bool {
        while self.cur.is_none() {
            if self.next_file >= self.files.len() {
                return false;
            }
            let f = self.files[self.next_file].clone();
            self.next_file += 1;
            self.line = 0;
            if f == "-" {
                self.cur = Some(Reader::Stdin(BufReader::with_capacity(1 << 16, std::io::stdin())));
                self.filename = Some("<stdin>".to_string());
            } else {
                self.filename = Some(f.clone());
                match File::open(&f) {
                    Ok(file) => self.cur = Some(Reader::File(BufReader::with_capacity(1 << 16, file))),
                    Err(e) => {
                        eprintln!("jq: error: Could not open {}: {}", f, os_error_text(&e));
                        self.failures += 1;
                    }
                }
            }
        }
        true
    }

    /// `-Rs`: every raw input file whole, read in one go rather than line by line.
    #[cold]
    fn read_all_raw(&mut self) -> String {
        let mut all = String::new();
        while self.open_raw() {
            let mut b = Vec::new();
            let r = match self.cur.as_mut() {
                Some(r) => r.read_rest(&mut b),
                None => continue,
            };
            let (lines, long) = count_lines(&b);
            self.line = lines;
            if let Err(e) = r {
                eprintln!("jq: error: {}", os_error_text(&e));
                self.failures += 1;
            }
            self.cur = None;
            let text = slurp_text(b, long);
            if all.is_empty() {
                all = text;
            } else {
                all.push_str(&text);
            }
        }
        all
    }

    /// Reads the next line, opening files in turn. `None` at the end of all input.
    fn read_more(&mut self) -> Option<Vec<u8>> {
        loop {
            if self.cur.is_none() && !self.open_raw() {
                return None;
            }
            let mut buf = Vec::new();
            let r = match self.cur.as_mut() {
                Some(r) => r.read_line(&mut buf),
                None => continue,
            };
            match r {
                Ok(0) => {
                    self.cur = None;
                    continue;
                }
                Ok(_) => {
                    if buf.last() == Some(&b'\n') {
                        self.line += 1;
                    }
                    return Some(buf);
                }
                Err(e) => {
                    eprintln!("jq: error: {}", os_error_text(&e));
                    self.failures += 1;
                    self.cur = None;
                }
            }
        }
    }

    fn next_raw(&mut self) -> Option<Result<Value, Value>> {
        if self.slurp {
            if self.slurped {
                return None;
            }
            self.slurped = true;
            return Some(Ok(Value::string(self.read_all_raw())));
        }
        // jq decodes each fgets chunk on its own, the last without its newline.
        let mut acc: Option<String> = None;
        while let Some(mut b) = self.read_more() {
            let whole = b.last() == Some(&b'\n');
            if whole {
                b.pop();
            }
            let text = match acc.take() {
                None => crate::json::utf8_lossy(b),
                Some(mut s) => {
                    push_lossy(&mut s, &b);
                    s
                }
            };
            if whole {
                return Some(Ok(Value::string(text)));
            }
            acc = Some(text);
        }
        acc.map(|v| Ok(Value::string(v)))
    }

    fn next_parsed(&mut self) -> Option<Result<Value, Value>> {
        loop {
            let got = match self.parser.as_mut() {
                Some(p) => p.next(),
                None => return None,
            };
            match got {
                Some(Parsed::Value(v)) => {
                    if self.slurp {
                        self.acc.push(v);
                        continue;
                    }
                    return Some(Ok(v));
                }
                Some(Parsed::Error(e)) => return Some(Err(e)),
                None => {}
            }
            if self.eof {
                break;
            }
            self.pull();
        }
        if self.slurp && !self.slurped {
            self.slurped = true;
            return Some(Ok(Value::arr(std::mem::take(&mut self.acc))));
        }
        None
    }

    // Feeds the parser pending[..end] and keeps the rest for the next block.
    fn feed_pending(&mut self, end: usize) {
        if let Some(p) = self.parser.as_mut() {
            if self.new_file {
                self.new_file = false;
                let (at, nl) = p.fed();
                self.files_at.push((at, nl, self.filename.clone().unwrap_or_default()));
            }
            p.feed(&self.pending[..end], false);
        }
        self.pending.drain(..end);
    }

    // Feeds the parser until a value cut by the end of the input can go on, or the input ends.
    #[inline(never)]
    fn pull(&mut self) {
        self.pull_once();
        while !self.eof && self.parser.as_mut().map_or(false, |p| p.waiting()) {
            self.pull_long();
        }
    }

    // While a long token waits, reads a file straight into the parser's buffer, so its bytes are copied once.
    fn pull_long(&mut self) {
        let p = match self.parser.as_mut() {
            Some(p) if self.block && !self.new_file => p,
            _ => return self.pull_once(),
        };
        let f = match self.cur.as_mut() {
            Some(f @ Reader::File(_)) => f,
            _ => return self.pull_once(),
        };
        let mut buf = p.take_buf();
        let start = buf.len();
        buf.extend_from_slice(&self.pending);
        self.pending.clear();
        // Reads go a block at a time, so the end of the file leaves at most a block of zeroed room.
        let mut got = Ok(0);
        while buf.len() - start < LONG {
            got = f.read_up_to(&mut buf, BLOCK);
            match got {
                Ok(n) if n == BLOCK => {}
                _ => break,
            }
        }
        let plain = crate::json::text_stop(&buf, start);
        let end = match got {
            Ok(_) if buf.len() == start => {
                self.cur = None;
                buf.len()
            }
            Ok(0) => {
                self.cur = None;
                buf.len()
            }
            // A newline stops text_stop, so with no stop the chunks are all 4095 bytes long.
            Ok(_) if plain == buf.len() => start + (buf.len() - start) / CHUNK * CHUNK,
            Ok(_) => start + chunk_boundary(&buf[start..]),
            Err(e) => {
                eprintln!("jq: error: {}", os_error_text(&e));
                self.failures += 1;
                self.cur = None;
                buf.len()
            }
        };
        self.pending.extend_from_slice(&buf[end..]);
        buf.truncate(end);
        p.put_buf(buf, start, plain.min(end));
    }

    // Feeds the parser the next block or line, or its end.
    fn pull_once(&mut self) {
        let more = if self.block {
            match self.read_block() {
                Some(end) => {
                    self.feed_pending(end);
                    return;
                }
                None => None,
            }
        } else {
            self.read_more()
        };
        match more {
            Some(b) => {
                if let Some(p) = self.parser.as_mut() {
                    if self.new_file {
                        self.new_file = false;
                        let (at, nl) = p.fed();
                        self.files_at.push((at, nl, self.filename.clone().unwrap_or_default()));
                    }
                    p.feed(&b, false);
                }
            }
            None => {
                self.eof = true;
                if let Some(p) = self.parser.as_mut() {
                    p.feed(&[], true);
                }
            }
        }
    }

}

impl InputSource for Inputs {
    fn next_input(&mut self) -> Option<Result<Value, Value>> {
        let r = if self.raw { self.next_raw() } else { self.next_parsed() };
        self.failures += self.deferred;
        self.deferred = 0;
        r
    }

    fn filename(&self) -> Value {
        match self.filename_now() {
            Some(f) => Value::str(f),
            None => Value::Null,
        }
    }

    fn line(&self) -> Value {
        Value::Num(self.line_now() as f64)
    }

    fn position(&self) -> String {
        match self.filename_now() {
            Some(f) => format!("{}:{}", f, self.line_now()),
            None => "<unknown>".to_string(),
        }
    }

    fn failures(&self) -> u32 {
        self.failures
    }

    fn finished(&mut self) -> bool {
        if self.slurp {
            return self.slurped;
        }
        if self.raw {
            return false;
        }
        loop {
            match self.parser.as_ref() {
                Some(p) if !p.idle() => return false,
                Some(_) => {}
                None => return true,
            }
            if self.eof {
                return true;
            }
            // Opening another file could fail before the input already read is processed.
            if self.next_file < self.files.len() {
                return false;
            }
            let before = self.failures;
            self.pull();
            self.deferred += self.failures - before;
            self.failures = before;
        }
    }
}

/// The C library's wording for an I/O error, without Rust's " (os error N)".
pub fn os_error_text(e: &std::io::Error) -> String {
    // jq.exe prints strerror's words, not Windows' own.
    if cfg!(windows) {
        match e.kind() {
            std::io::ErrorKind::NotFound => return "No such file or directory".to_string(),
            std::io::ErrorKind::PermissionDenied => return "Permission denied".to_string(),
            _ => {}
        }
    }
    let s = e.to_string();
    match s.find(" (os error") {
        Some(i) => s[..i].to_string(),
        None => s,
    }
}

/// Reads a whole file, for `-f`, `--rawfile` and `--slurpfile`.
pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
    let mut f = File::open(path).map_err(|e| format!("Could not open {}: {}", path, os_error_text(&e)))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| format!("Could not read {}: {}", path, os_error_text(&e)))?;
    Ok(buf)
}

// The end of the fgets chunk that starts at `p`.
fn chunk_end(b: &[u8], p: usize) -> usize {
    let lim = b.len().min(p + CHUNK);
    match crate::json::first_newline(&b[p..lim]) {
        Some(k) => p + k + 1,
        None => lim,
    }
}

fn is_cont(c: u8) -> bool {
    (c as i8) < -64
}

// Appends chunk `b` decoded as jq does. A character cut at either end is the common bad case and
// skips replace_bad, which is slow on non-ASCII text.
#[cold]
fn push_lossy(out: &mut String, b: &[u8]) {
    let mut n = 0;
    while n < 3 && n < b.len() && is_cont(b[n]) {
        n += 1;
    }
    let mut i = b.len();
    while i > n && b.len() - i < 3 && is_cont(b[i - 1]) {
        i -= 1;
    }
    let mut end = b.len();
    if i > n {
        let need = match b[i - 1] {
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => 0,
        };
        if need > b.len() - (i - 1) {
            end = i - 1;
        }
    }
    match std::str::from_utf8(&b[n..end]) {
        Ok(t) => {
            for _ in 0..n {
                out.push('\u{FFFD}');
            }
            out.push_str(t);
            if end < b.len() {
                out.push('\u{FFFD}');
            }
        }
        Err(_) => out.push_str(&crate::json::replace_bad(b)),
    }
}

// Newlines in `b`, and whether some run of 2040 bytes has none, as any 4095-byte chunk must.
fn count_lines(b: &[u8]) -> (u64, bool) {
    let mut total = 0;
    let mut long = false;
    for block in b.chunks(2040) {
        let mut n = 0;
        for run in block.chunks(255) {
            n += run.iter().fold(0u8, |n, c| n + (*c == b'\n') as u8) as usize;
        }
        long |= n == 0 && block.len() == 2040;
        total += n;
    }
    (total as u64, long)
}

// Whether a 4095-byte chunk of a long line in valid UTF-8 `b` ends inside a character.
fn splits_char(b: &[u8]) -> bool {
    let mut p = 0;
    while p < b.len() {
        p = chunk_end(b, p);
        if p < b.len() && b[p - 1] != b'\n' && is_cont(b[p]) {
            return true;
        }
    }
    false
}

// Valid text whose long lines jq cuts inside characters: each cut-off part becomes U+FFFD.
#[cold]
fn cut_text(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(b.len() + 64);
    let mut p = 0;
    while p < b.len() {
        let e = chunk_end(b, p);
        let mut a = p;
        while !s.is_char_boundary(a) {
            a += 1;
            out.push('\u{FFFD}');
        }
        let mut z = e;
        while z > a && !s.is_char_boundary(z) {
            z -= 1;
        }
        out.push_str(&s[a..z]);
        if z < e {
            out.push('\u{FFFD}');
        }
        p = e;
    }
    out
}

// One file's text as jq slurps it: each fgets chunk decoded on its own, so a sequence cut off by
// a chunk end becomes U+FFFD along with the rest of the chunk, newline included.
#[cold]
fn slurp_text(b: Vec<u8>, long: bool) -> String {
    let b = match String::from_utf8(b) {
        Ok(s) if !long || !splits_char(s.as_bytes()) => return s,
        Ok(s) => return cut_text(&s),
        Err(e) => e.into_bytes(),
    };
    let mut out = String::with_capacity(b.len() + b.len() / 2);
    let mut p = 0;
    while p < b.len() {
        if !long {
            // Lines are chunks, so text before the line with the next bad byte goes in whole.
            match std::str::from_utf8(&b[p..]) {
                Ok(t) => {
                    out.push_str(t);
                    break;
                }
                Err(e) => {
                    let s = p + chunk_boundary(&b[p..p + e.valid_up_to()]);
                    if let Ok(t) = std::str::from_utf8(&b[p..s]) {
                        out.push_str(t);
                    }
                    p = s;
                }
            }
        }
        let end = chunk_end(&b, p);
        push_lossy(&mut out, &b[p..end]);
        p = end;
    }
    out
}
