//! Data formats besides JSON, as jaq's `--from` and `--to` name them, and the inputs read in them.

pub mod cbor;
pub mod csv;
pub mod toml;
pub mod xml;
pub mod yaml;

use crate::builtins::InputSource;
use crate::json;
use crate::value::{Map, Value};
use std::io::{BufRead, BufReader, Read};
use std::rc::Rc;

/// A format that rjq reads input in or writes output in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    /// Lines of text, as `-R` and `-r`.
    Raw,
    /// NUL-terminated text, as `--raw-input0` and `--raw-output0`.
    Raw0,
    #[default]
    Json,
    Cbor,
    Yaml,
    Toml,
    Xml,
    Csv,
    Tsv,
}

impl Format {
    /// Every format name, as the usage message lists them.
    pub const ALL: &'static str = "raw, raw0, json, cbor, yaml, toml, xml, csv, tsv";

    /// The format called `name`.
    pub fn parse(name: &str) -> Option<Format> {
        match name {
            "raw" => Some(Format::Raw),
            "raw0" => Some(Format::Raw0),
            "json" => Some(Format::Json),
            "cbor" => Some(Format::Cbor),
            "yaml" => Some(Format::Yaml),
            "toml" => Some(Format::Toml),
            "xml" => Some(Format::Xml),
            "csv" => Some(Format::Csv),
            "tsv" => Some(Format::Tsv),
            _ => None,
        }
    }

    /// The format a file name's extension implies, as jaq picks it.
    pub fn from_path(path: &str) -> Option<Format> {
        let ext = std::path::Path::new(path).extension()?.to_str()?;
        match ext {
            "cbor" => Some(Format::Cbor),
            "toml" => Some(Format::Toml),
            "xml" | "xhtml" => Some(Format::Xml),
            "yml" | "yaml" => Some(Format::Yaml),
            "json" => Some(Format::Json),
            "csv" => Some(Format::Csv),
            "tsv" => Some(Format::Tsv),
            _ => None,
        }
    }
}

/// Appends `v` in `fmt` to `out` with what jaq writes around it; JSON and raw output are the caller's.
pub fn write(v: &Value, fmt: Format, style: &json::Style, join: bool, out: &mut Vec<u8>) -> Result<(), String> {
    match fmt {
        Format::Cbor => {
            cbor::write(v, out);
            Ok(())
        }
        Format::Csv | Format::Tsv => {
            csv::write(v, fmt == Format::Tsv, out)?;
            out.push(b'\n');
            Ok(())
        }
        Format::Yaml => {
            let mut s = String::new();
            if !join {
                s.push_str("---\n");
            }
            let pad;
            let indent = if !style.pretty {
                None
            } else if style.tab {
                Some("\t")
            } else {
                pad = " ".repeat(style.indent);
                Some(pad.as_str())
            };
            let colors = style.colors.as_ref().map(|_| match std::env::var("JQ_COLORS") {
                Ok(spec) => yaml::colors_from(&spec, Some(yaml::default_colors())),
                Err(_) => yaml::default_colors(),
            });
            // jaq sorts keys only for JSON and YAML.
            yaml::write_with(v, &yaml::Layout { indent, sort_keys: style.sort_keys, colors: colors.as_ref() }, &mut s);
            s.push('\n');
            if !join {
                s.push_str("...\n");
            }
            out.extend_from_slice(s.as_bytes());
            Ok(())
        }
        Format::Toml => {
            let mut s = String::new();
            toml::write(v, &mut s)?;
            out.extend_from_slice(s.as_bytes());
            Ok(())
        }
        Format::Xml => {
            let mut s = String::new();
            xml::write(v, &mut s)?;
            if !join {
                s.push('\n');
            }
            out.extend_from_slice(s.as_bytes());
            Ok(())
        }
        Format::Raw | Format::Raw0 | Format::Json => {
            out.extend_from_slice(json::to_json(v).as_bytes());
            out.push(b'\n');
            Ok(())
        }
    }
}

/// A copy of `v` with every object's keys in order.
pub fn sorted(v: &Value) -> Value {
    match v {
        Value::Arr(a) => {
            let mut items = Vec::with_capacity(a.len());
            for x in a.iter() {
                items.push(sorted(x));
            }
            Value::arr(items)
        }
        Value::Obj(m) => {
            let mut out = Map::with_capacity(m.len());
            for k in m.sorted_keys() {
                let x = match m.get(&k) {
                    Some(x) => sorted(x),
                    None => Value::Null,
                };
                out.insert(k, x);
            }
            Value::obj(out)
        }
        _ => v.clone(),
    }
}

/// The key that a non-string CBOR map key or XML name becomes: its JSON text.
pub fn key_of(v: Value) -> Rc<String> {
    match v.rc_string() {
        Some(s) => s,
        None => match v {
            Value::Bytes(b) => Rc::new(json::utf8_lossy(b.to_vec())),
            _ => Rc::new(json::to_json(&v)),
        },
    }
}

/// Reads input files in a format other than JSON and raw lines, one file at a time.
pub struct FileInputs {
    files: Vec<String>,
    next_file: usize,
    fmt: Format,
    slurp: bool,
    slurped: bool,
    filename: Option<String>,
    // NUL-separated text streams from here; other formats read the file whole.
    reader: Option<Reader>,
    // The current file whole; formats read lazily parse from `pos`.
    data: Vec<u8>,
    pos: usize,
    // Newlines counted so far in the current file, and up to which byte.
    counted: std::cell::Cell<(usize, usize)>,
    // Values of a format parsed all at once, and how many are taken.
    queue: Vec<Value>,
    taken: usize,
    // An error found after the values in `queue`, raised once they are taken.
    pending: Option<String>,
    // YAML documents, read one at a time.
    yaml: Option<yaml::Docs<String>>,
    lines: usize,
    failures: u32,
    // How many fields the last CSV or TSV row had.
    width: usize,
    // A CSV or TSV file that is UTF-8, in place of `data`, so fields need no check of their own.
    text: Option<String>,
}

impl FileInputs {
    pub fn new(files: Vec<String>, fmt: Format, slurp: bool) -> FileInputs {
        FileInputs {
            files,
            next_file: 0,
            fmt,
            slurp,
            slurped: false,
            filename: None,
            reader: None,
            data: Vec::new(),
            pos: 0,
            counted: std::cell::Cell::new((0, 0)),
            queue: Vec::new(),
            taken: 0,
            pending: None,
            yaml: None,
            lines: 0,
            failures: 0,
            width: 0,
            text: None,
        }
    }

    // The current file's bytes.
    fn bytes(&self) -> &[u8] {
        match &self.text {
            Some(s) => s.as_bytes(),
            None => &self.data,
        }
    }

    fn lazy(&self) -> bool {
        matches!(self.fmt, Format::Cbor | Format::Csv | Format::Tsv)
    }

    // Loads the next readable file; false at the end of all files.
    fn open_next(&mut self) -> Result<bool, String> {
        loop {
            if self.next_file >= self.files.len() {
                return Ok(false);
            }
            let f = self.files[self.next_file].clone();
            self.next_file += 1;
            self.data = Vec::new();
            self.text = None;
            self.reader = None;
            self.pos = 0;
            self.counted.set((0, 0));
            self.queue = Vec::new();
            self.taken = 0;
            self.pending = None;
            self.yaml = None;
            self.lines = 0;
            let stream = self.fmt == Format::Raw0;
            let r = if f == "-" {
                self.filename = Some("<stdin>".to_string());
                if stream {
                    self.reader = Some(Reader::Stdin(BufReader::with_capacity(1 << 16, std::io::stdin())));
                    Ok(())
                } else {
                    std::io::stdin().lock().read_to_end(&mut self.data).map(|_| ())
                }
            } else {
                self.filename = Some(f.clone());
                match std::fs::File::open(&f) {
                    Ok(file) if stream => {
                        self.reader = Some(Reader::File(BufReader::with_capacity(1 << 16, file)));
                        Ok(())
                    }
                    Ok(mut file) => file.read_to_end(&mut self.data).map(|_| ()),
                    Err(e) => {
                        eprintln!("jq: error: Could not open {}: {}", f, crate::io::os_error_text(&e));
                        self.failures += 1;
                        continue;
                    }
                }
            };
            if let Err(e) = r {
                eprintln!("jq: error: {}", crate::io::os_error_text(&e));
                self.failures += 1;
                continue;
            }
            if matches!(self.fmt, Format::Csv | Format::Tsv) {
                match json::into_text(std::mem::take(&mut self.data)) {
                    Ok(s) => self.text = Some(s),
                    Err(b) => self.data = b,
                }
            }
            if !self.lazy() && !stream {
                let data = std::mem::take(&mut self.data);
                self.lines = json::count_newlines(&data);
                if self.fmt == Format::Yaml {
                    let text = String::from_utf8(data).map_err(|e| e.utf8_error().to_string())?;
                    self.yaml = Some(yaml::docs(text));
                    return Ok(true);
                }
                let text = match json::as_text(&data) {
                    Some(t) => t,
                    None => return Err(std::str::from_utf8(&data).err().map(|e| e.to_string()).unwrap_or_default()),
                };
                match self.fmt {
                    Format::Toml => self.queue = toml::parse(text)?,
                    _ => {
                        // jaq gives the XML nodes before a syntax error, then the error.
                        let (vals, err) = xml::parse_partial(text);
                        self.queue = vals;
                        self.pending = err;
                    }
                }
            }
            return Ok(true);
        }
    }

    // The next value of the current file, if it has one left.
    fn take(&mut self) -> Option<Result<Value, String>> {
        match self.fmt {
            Format::Raw0 => {
                let mut buf = Vec::new();
                let r = match self.reader.as_mut()? {
                    Reader::Stdin(r) => r.read_until(0, &mut buf),
                    Reader::File(r) => r.read_until(0, &mut buf),
                };
                match r {
                    Ok(0) => {
                        self.reader = None;
                        None
                    }
                    Ok(_) => {
                        if buf.last() == Some(&0) {
                            buf.pop();
                        } else {
                            self.reader = None;
                        }
                        self.lines += json::count_newlines(&buf);
                        Some(Ok(Value::string(json::utf8_lossy(buf))))
                    }
                    Err(e) => {
                        self.reader = None;
                        Some(Err(crate::io::os_error_text(&e)))
                    }
                }
            }
            Format::Csv | Format::Tsv => {
                let tsv = self.fmt == Format::Tsv;
                match &self.text {
                    Some(s) => csv::next_row_sized(s.as_bytes(), Some(s), &mut self.pos, tsv, &mut self.width).map(Ok),
                    None => csv::next_row_sized(&self.data, None, &mut self.pos, tsv, &mut self.width).map(Ok),
                }
            }
            Format::Cbor => {
                let r = cbor::next(&self.data, &mut self.pos);
                if let Some(Err(_)) = r {
                    self.pos = self.data.len();
                }
                r
            }
            Format::Yaml => {
                let r = self.yaml.as_mut()?.next();
                if !matches!(r, Some(Ok(_))) {
                    self.yaml = None;
                }
                r
            }
            _ => {
                if self.taken >= self.queue.len() {
                    return self.pending.take().map(Err);
                }
                let v = std::mem::replace(&mut self.queue[self.taken], Value::Null);
                self.taken += 1;
                Some(Ok(v))
            }
        }
    }

    fn next_value(&mut self) -> Option<Result<Value, String>> {
        loop {
            if self.filename.is_some() || self.next_file > 0 {
                if let Some(r) = self.take() {
                    return Some(r);
                }
            }
            match self.open_next() {
                Ok(true) => {}
                Ok(false) => return None,
                Err(e) => return Some(Err(e)),
            }
        }
    }

    fn line_now(&self) -> usize {
        if self.lazy() {
            let d = self.bytes();
            let end = self.pos.min(d.len());
            let (from, lines) = self.counted.get();
            let from = from.min(end);
            let lines = lines + json::count_newlines(&d[from..end]);
            self.counted.set((end, lines));
            lines
        } else {
            self.lines
        }
    }
}

impl InputSource for FileInputs {
    fn next_input(&mut self) -> Option<Result<Value, Value>> {
        if !self.slurp {
            return match self.next_value() {
                Some(Ok(v)) => Some(Ok(v)),
                Some(Err(e)) => Some(Err(Value::string(e))),
                None => None,
            };
        }
        if self.slurped {
            return None;
        }
        self.slurped = true;
        let mut all = Vec::new();
        loop {
            match self.next_value() {
                Some(Ok(v)) => all.push(v),
                Some(Err(e)) => return Some(Err(Value::string(e))),
                None => return Some(Ok(Value::arr(all))),
            }
        }
    }

    fn filename(&self) -> Value {
        match &self.filename {
            Some(f) => Value::str(f),
            None => Value::Null,
        }
    }

    fn line(&self) -> Value {
        Value::num(self.line_now() as f64)
    }

    fn position(&self) -> String {
        match &self.filename {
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
        self.next_file >= self.files.len() && self.reader.is_none() && self.pos >= self.bytes().len() && self.taken >= self.queue.len() && self.pending.is_none() && self.yaml.is_none()
    }
}

enum Reader {
    Stdin(BufReader<std::io::Stdin>),
    File(BufReader<std::fs::File>),
}
