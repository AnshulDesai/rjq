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
    eof: bool,
}

impl Inputs {
    pub fn new(files: Vec<String>, raw: bool, slurp: bool, stream: bool, seq: bool, stream_errors: bool, strict: bool) -> Inputs {
        let mut parser = if raw { None } else { Some(Parser::new(stream, seq, stream_errors)) };
        if let Some(p) = parser.as_mut() {
            p.strict = strict;
        }
        Inputs { files, next_file: 0, cur: None, filename: None, line: 0, parser, raw, slurp, slurped: false, acc: Vec::new(), failures: 0, eof: false }
    }

    /// Reads the next line, opening files in turn. `None` at the end of all input.
    fn read_more(&mut self) -> Option<Vec<u8>> {
        loop {
            if self.cur.is_none() {
                if self.next_file >= self.files.len() {
                    return None;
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
                            continue;
                        }
                    }
                }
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
            let mut all = Vec::new();
            while let Some(b) = self.read_more() {
                all.extend_from_slice(&b);
            }
            return Some(Ok(Value::string(crate::json::utf8_lossy(all))));
        }
        let mut acc: Option<Vec<u8>> = None;
        while let Some(mut b) = self.read_more() {
            if b.last() == Some(&b'\n') {
                b.pop();
                let mut v = acc.take().unwrap_or_default();
                v.extend_from_slice(&b);
                return Some(Ok(Value::string(crate::json::utf8_lossy(v))));
            }
            acc.get_or_insert_with(Vec::new).extend_from_slice(&b);
        }
        acc.map(|v| Ok(Value::string(crate::json::utf8_lossy(v))))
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
            match self.read_more() {
                Some(b) => {
                    if let Some(p) = self.parser.as_mut() {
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
        if self.slurp && !self.slurped {
            self.slurped = true;
            return Some(Ok(Value::arr(std::mem::take(&mut self.acc))));
        }
        None
    }

}

impl InputSource for Inputs {
    fn next_input(&mut self) -> Option<Result<Value, Value>> {
        if self.raw { self.next_raw() } else { self.next_parsed() }
    }

    fn filename(&self) -> Value {
        match &self.filename {
            Some(f) => Value::str(f),
            None => Value::Null,
        }
    }

    fn line(&self) -> Value {
        Value::Num(self.line as f64)
    }

    fn position(&self) -> String {
        match &self.filename {
            Some(f) => format!("{}:{}", f, self.line),
            None => "<unknown>".to_string(),
        }
    }

    fn failures(&self) -> u32 {
        self.failures
    }
}

/// The C library's wording for an I/O error, without Rust's " (os error N)".
pub fn os_error_text(e: &std::io::Error) -> String {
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
