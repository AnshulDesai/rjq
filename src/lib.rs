//! rjq as a library: compile jq programs, run them on JSON values, and print the results as jq 1.8.1 does.
//! Parsing and printing recurse per nesting level, so run deep input on a big stack; `debug` writes to stderr, as in jq.

mod ast;
mod builtins;
mod compile;
mod fmt;
mod io;
mod jaq;
mod json;
mod lexer;
mod names;
mod num;
mod ops;
mod parser;
mod program;
mod regex;
mod syntax;
mod testrun;
mod time;
mod value;
mod vm;

use std::rc::Rc;

pub use fmt::Format;
pub use value::Kind;

/// The jq version that rjq matches.
pub const VERSION: &str = "1.8.1";

/// What `$JQ_BUILD_CONFIGURATION` and `--build-configuration` report.
pub const BUILD_CONFIGURATION: &str = "rjq (Rattle)";

/// A JSON value as jq sees it; copies share their contents.
#[derive(Clone, Debug)]
pub struct Value(value::Value);

impl Value {
    pub fn null() -> Value {
        Value(value::Value::Null)
    }

    pub fn bool(b: bool) -> Value {
        Value(value::Value::from_bool(b))
    }

    pub fn number(x: f64) -> Value {
        Value(value::Value::num(x))
    }

    pub fn string(s: &str) -> Value {
        Value(value::Value::str(s))
    }

    /// A string that takes ownership of `s`.
    pub fn from_string(s: String) -> Value {
        Value(value::Value::string(s))
    }

    /// An array of `items`.
    pub fn array(items: Vec<Value>) -> Value {
        let mut v = Vec::with_capacity(items.len());
        for item in items {
            v.push(item.0);
        }
        Value(value::Value::arr(v))
    }

    /// An object with `entries` in order; a repeated key keeps its first place and its last value.
    pub fn object(entries: Vec<(String, Value)>) -> Value {
        let mut m = value::Map::with_capacity(entries.len());
        for (k, v) in entries {
            m.insert(Rc::new(k), v.0);
        }
        Value(value::Value::obj(m))
    }

    /// Parses exactly one JSON value, failing with jq's message as `--argjson` and `fromjson` see it.
    pub fn parse(text: &str) -> Result<Value, String> {
        match json::parse_one(text) {
            Ok(v) => Ok(Value(v)),
            Err(e) => Err(e),
        }
    }

    /// Parses a sequence of JSON values, as jq reads its input; the error is jq's parse error text.
    pub fn parse_all(text: &str) -> Result<Vec<Value>, String> {
        Value::parse_all_bytes(text.as_bytes())
    }

    /// `parse_all` over bytes that may not be UTF-8, which jq replaces as it reads.
    pub fn parse_all_bytes(bytes: &[u8]) -> Result<Vec<Value>, String> {
        let mut p = json::Parser::new(false, false, false);
        p.feed(bytes, true);
        let mut vals = Vec::new();
        while let Some(r) = p.next() {
            match r {
                json::Parsed::Value(v) => vals.push(Value(v)),
                json::Parsed::Error(e) => return Err(text_of(&e)),
            }
        }
        Ok(vals)
    }

    /// Which of jq's seven kinds the value is.
    pub fn kind(&self) -> Kind {
        self.0.kind()
    }

    /// jq's `type`: "null", "boolean", "number", "string", "array" or "object".
    pub fn type_name(&self) -> &'static str {
        self.0.type_name()
    }

    /// Whether jq treats the value as true: anything but `null` and `false`.
    pub fn is_truthy(&self) -> bool {
        self.0.is_truthy()
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self.0 {
            value::Value::True => Some(true),
            value::Value::False => Some(false),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        self.0.as_f64()
    }

    pub fn as_str(&self) -> Option<&str> {
        self.0.as_str()
    }

    /// The bytes of a string or byte string.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match &self.0 {
            value::Value::Str(s) => Some(s.as_bytes()),
            value::Value::Tiny(n, b) => Some(&b[..*n as usize]),
            value::Value::Bytes(b) => Some(b.as_slice()),
            _ => None,
        }
    }

    /// An array's length, an object's entry count, or a string's length in bytes.
    pub fn len(&self) -> Option<usize> {
        match &self.0 {
            value::Value::Arr(a) => Some(a.len()),
            value::Value::Obj(m) => Some(m.len()),
            v => v.as_str().map(|s| s.len()),
        }
    }

    /// Whether `len` is zero.
    pub fn is_empty(&self) -> bool {
        self.len() == Some(0)
    }

    /// An array's element at `i`.
    pub fn index(&self, i: usize) -> Option<Value> {
        match &self.0 {
            value::Value::Arr(a) if i < a.len() => Some(Value(a[i].clone())),
            _ => None,
        }
    }

    /// An object's value for `key`.
    pub fn get(&self, key: &str) -> Option<Value> {
        match &self.0 {
            value::Value::Obj(m) => m.get(key).map(|v| Value(v.clone())),
            _ => None,
        }
    }

    /// An array's elements.
    pub fn elements(&self) -> Option<Vec<Value>> {
        match &self.0 {
            value::Value::Arr(a) => {
                let mut out = Vec::with_capacity(a.len());
                for v in a.iter() {
                    out.push(Value(v.clone()));
                }
                Some(out)
            }
            _ => None,
        }
    }

    /// An object's entries in insertion order, which jq keeps.
    pub fn entries(&self) -> Option<Vec<(String, Value)>> {
        match &self.0 {
            value::Value::Obj(m) => {
                let mut out = Vec::with_capacity(m.len());
                for (k, v) in m.entries().iter() {
                    out.push((k.as_str().to_string(), Value(v.clone())));
                }
                Some(out)
            }
            _ => None,
        }
    }

    /// The JSON text, formatted exactly as jq prints it with `style`, with no trailing newline.
    pub fn to_json(&self, style: &Style) -> String {
        let mut out = String::new();
        json::dump(&self.0, &style.0, &mut out);
        out
    }

    /// Appends the value in `format` (not JSON or raw text) to `out`, as jaq writes it; `join` is `-j`.
    pub fn write_format(&self, format: Format, style: &Style, join: bool, out: &mut Vec<u8>) -> Result<(), String> {
        fmt::write(&self.0, format, &style.0, join, out)
    }

    /// Appends the JSON text to `buf`, writing `buf` out to `w` whenever it grows large; the rest stays in `buf`.
    pub fn write_json<W: std::io::Write>(&self, style: &Style, buf: &mut String, w: &mut W) -> std::io::Result<()> {
        json::dump_to(&self.0, &style.0, buf, w)
    }
}

impl PartialEq for Value {
    /// jq's `==`: numbers by value, objects regardless of key order.
    fn eq(&self, other: &Value) -> bool {
        value::equal(&self.0, &other.0)
    }
}

/// How `to_json` lays out and colors its text.
#[derive(Clone)]
pub struct Style(json::Style);

impl Style {
    /// One line with no spaces, as `jq -c`.
    pub fn compact() -> Style {
        Style(json::Style::compact())
    }

    /// One entry per line indented by `indent` spaces, as `jq --indent N`; jq's default is 2.
    pub fn pretty(indent: usize) -> Style {
        Style(json::Style { pretty: true, indent: indent.min(7), ..json::Style::compact() })
    }

    /// One entry per line indented by tabs, as `jq --tab`.
    pub fn tabs() -> Style {
        Style(json::Style { pretty: true, tab: true, ..json::Style::compact() })
    }

    /// Sorts object keys, as `jq -S`.
    pub fn sort_keys(mut self, on: bool) -> Style {
        self.0.sort_keys = on;
        self
    }

    /// Escapes every non-ASCII character, as `jq -a`.
    pub fn ascii(mut self, on: bool) -> Style {
        self.0.ascii = on;
        self
    }

    /// Colors the text with these escape sequences, as `jq -C`, or not at all.
    pub fn colors(mut self, colors: Option<Colors>) -> Style {
        self.0.colors = colors.map(|c| c.0);
        self
    }

    /// The same options on one line, as jq's `debug` prints.
    pub fn flat(&self) -> Style {
        Style(json::Style { pretty: false, indent: 0, tab: false, ..self.0.clone() })
    }
}

/// The escape sequences that color each kind of value.
#[derive(Clone)]
pub struct Colors(json::Colors);

impl Colors {
    /// jq 1.8.1's colors.
    pub fn jq_default() -> Colors {
        Colors(json::Colors::default_set())
    }

    /// Colors from a `JQ_COLORS` spec, or `None` where jq prints "Failed to set $JQ_COLORS".
    pub fn parse(spec: &str) -> Option<Colors> {
        json::Colors::parse(spec).map(Colors)
    }
}

/// What a program is compiled with: its `$name` variables, `$ARGS`, and where `import` looks.
pub struct Options {
    named: value::Map,
    positional: Vec<value::Value>,
    lib_paths: Vec<String>,
    origin: String,
    prog_dir: String,
}

impl Default for Options {
    fn default() -> Options {
        Options::new()
    }
}

impl Options {
    /// No variables and no library paths.
    pub fn new() -> Options {
        Options { named: value::Map::new(), positional: Vec::new(), lib_paths: Vec::new(), origin: String::new(), prog_dir: ".".to_string() }
    }

    /// Whether `$name` is set already; like jq, the first value given for a name wins.
    pub fn has_named(&self, name: &str) -> bool {
        self.named.contains_key(name)
    }

    /// Sets `$name` to `value` unless it is set, as `--argjson`.
    pub fn named(&mut self, name: &str, value: Value) {
        if !self.has_named(name) {
            self.named.insert(Rc::new(name.to_string()), value.0);
        }
    }

    /// Sets `$name` to the string `value` unless it is set, as `--arg`.
    pub fn arg(&mut self, name: &str, value: &str) {
        self.named(name, Value::string(value));
    }

    /// Sets `$name` to the JSON in `text` unless it is set, as `--argjson`.
    pub fn argjson(&mut self, name: &str, text: &str) -> Result<(), String> {
        if !self.has_named(name) {
            let v = Value::parse(text)?;
            self.named(name, v);
        }
        Ok(())
    }

    /// Appends to `$ARGS.positional`, as `--args` and `--jsonargs`.
    pub fn positional(&mut self, value: Value) {
        self.positional.push(value.0);
    }

    /// Adds a directory that `import` and `include` search, as `-L`; `~` and `$ORIGIN` expand as in jq.
    pub fn library_path(&mut self, path: &str) {
        self.lib_paths.push(path.to_string());
    }

    /// What `$ORIGIN` means in library paths: the directory of jq's executable.
    pub fn origin(&mut self, dir: &str) {
        self.origin = dir.to_string();
    }

    /// The directory that relative library paths of `jq -f` resolve against.
    pub fn program_dir(&mut self, dir: &str) {
        self.prog_dir = dir.to_string();
    }
}

/// A compile error, with jq's message.
pub struct CompileError(program::CompileError);

impl CompileError {
    /// jq's message, without the location.
    pub fn message(&self) -> &str {
        &self.0.msg
    }

    /// The byte offset in the source where jq places the error, if it has one.
    pub fn offset(&self) -> Option<usize> {
        self.0.pos
    }

    /// What jq prints to stderr for `errors` in `src`, ending with "jq: N compile error(s)".
    pub fn report(errors: &[CompileError], src: &str) -> String {
        let mut plain = Vec::with_capacity(errors.len());
        for e in errors {
            plain.push(program::CompileError { msg: e.0.msg.clone(), pos: e.0.pos, len: e.0.len });
        }
        program::report(&plain, src)
    }
}

impl std::fmt::Debug for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.msg)
    }
}

/// A compiled jq program.
pub struct Program {
    compiled: program::Compiled,
    lib_paths: Vec<String>,
    origin: String,
}

impl Program {
    /// Compiles `src`, or gives every error jq would report.
    pub fn compile(src: &str, opts: &Options) -> Result<Program, Vec<CompileError>> {
        let mut args = value::Map::new();
        args.insert(builtins::key("positional"), value::Value::arr(opts.positional.clone()));
        args.insert(builtins::key("named"), value::Value::obj(opts.named.clone()));
        let mut vars: Vec<(String, value::Value)> = Vec::new();
        for (k, v) in opts.named.entries() {
            vars.push((k.as_str().to_string(), v.clone()));
        }
        vars.push(("ARGS".to_string(), value::Value::obj(args)));
        vars.push(("JQ_BUILD_CONFIGURATION".to_string(), value::Value::str(BUILD_CONFIGURATION)));
        let popts = program::Options { lib_paths: opts.lib_paths.clone(), origin: opts.origin.clone(), prog_dir: opts.prog_dir.clone() };
        match program::compile(src, &vars, &popts) {
            Ok(compiled) => Ok(Program { compiled, lib_paths: opts.lib_paths.clone(), origin: opts.origin.clone() }),
            Err(errs) => {
                let mut out = Vec::with_capacity(errs.len());
                for e in errs {
                    out.push(CompileError(e));
                }
                Err(out)
            }
        }
    }

    /// The bytecode listing that `--debug-dump-disasm` prints.
    pub fn disasm(&self) -> String {
        compile::disasm(&self.compiled.prog)
    }

    /// A run that has no input yet; give it one with `start`.
    pub fn runner(&self) -> Run {
        let mut ctx = builtins::Ctx::new();
        ctx.search_list = self.lib_paths.clone();
        ctx.jq_origin = value::Value::str(&self.origin);
        let cwd = std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        ctx.prog_origin = value::Value::str(&cwd);
        ctx.module_meta = self.compiled.module_meta.clone();
        Run { vm: vm::Vm::new(self.compiled.prog.clone(), self.compiled.globals.clone(), ctx), stopped: true }
    }

    /// Runs the program on `input`; iterate for its outputs.
    pub fn run(&self, input: Value) -> Run {
        let mut r = self.runner();
        r.start(input);
        r
    }
}

/// Why a run stopped early.
#[derive(Clone, Debug)]
pub enum Error {
    /// An error that nothing caught, with its value: the message string, or what `error(v)` raised.
    Raised(Value),
    /// `halt` or `halt_error`: the exit code, and the message to print, if any.
    Halt(i32, Option<Value>),
}

impl Error {
    /// The text after "jq: error (at <position>)" in jq's report, as `: msg` or ` (not a string): json`.
    pub fn message(&self) -> String {
        match self {
            Error::Raised(v) => match v.as_str() {
                Some(s) => format!(": {}", s),
                None => format!(" (not a string): {}", json::to_json(&v.0)),
            },
            Error::Halt(_, m) => halt_text(m),
        }
    }

    /// Exactly what jq writes to stderr for this error, given the input position (see `Run::input_position`).
    pub fn report(&self, position: &str) -> String {
        match self {
            Error::Raised(_) => format!("jq: error (at {}){}\n", position, self.message()),
            Error::Halt(_, m) => halt_text(m),
        }
    }
}

fn halt_text(m: &Option<Value>) -> String {
    match m {
        Some(v) => match &v.0 {
            value::Value::Null => String::new(),
            x => match x.as_str() {
                Some(s) => s.to_string(),
                None => format!("{}\n", json::to_json(x)),
            },
        },
        None => String::new(),
    }
}

fn text_of(e: &value::Value) -> String {
    match e.as_str() {
        Some(s) => s.to_string(),
        None => json::to_json(e),
    }
}

/// How `Inputs::files` reads, as jq's input flags.
#[derive(Clone, Default)]
pub struct InputOptions {
    /// Each line is a string, as `-R`.
    pub raw: bool,
    /// All inputs are one array, or with `raw` one string, as `-s`.
    pub slurp: bool,
    /// Inputs are streamed as `[path, leaf]` events, as `--stream`.
    pub stream: bool,
    /// RS-separated JSON text sequences, as `--seq`.
    pub seq: bool,
    /// Parse errors become stream events, as `--stream-errors`.
    pub stream_errors: bool,
    /// Rejects what jq 1.8.1 accepts beyond RFC 8259, as `--strict`.
    pub strict: bool,
    /// The input format, as `--from`; `Raw` is `-R`.
    pub format: Format,
}

/// Where `input` and `inputs` read from.
pub struct Inputs(Box<dyn builtins::InputSource>);

impl Inputs {
    /// The files in order, `-` meaning stdin, read as jq reads them.
    pub fn files(files: Vec<String>, opts: &InputOptions) -> Inputs {
        match opts.format {
            Format::Json | Format::Raw => {
                let raw = opts.raw || opts.format == Format::Raw;
                Inputs(Box::new(io::Inputs::new(files, raw, opts.slurp, opts.stream, opts.seq, opts.stream_errors, opts.strict)))
            }
            f => Inputs(Box::new(fmt::FileInputs::new(files, f, opts.slurp))),
        }
    }

    /// Values already parsed.
    pub fn values(values: Vec<Value>) -> Inputs {
        let mut v = Vec::with_capacity(values.len());
        for x in values {
            v.push(x.0);
        }
        Inputs(Box::new(ValueList { values: v, next: 0 }))
    }
}

struct ValueList {
    values: Vec<value::Value>,
    next: usize,
}

impl builtins::InputSource for ValueList {
    fn next_input(&mut self) -> Option<Result<value::Value, value::Value>> {
        if self.next >= self.values.len() {
            return None;
        }
        let v = std::mem::replace(&mut self.values[self.next], value::Value::Null);
        self.next += 1;
        Some(Ok(v))
    }

    fn filename(&self) -> value::Value {
        value::Value::Null
    }

    fn line(&self) -> value::Value {
        value::Value::num(0.0)
    }

    fn position(&self) -> String {
        "<unknown>".to_string()
    }

    fn failures(&self) -> u32 {
        0
    }

    fn finished(&mut self) -> bool {
        self.next >= self.values.len()
    }
}

/// One machine running a program, input after input; iterating gives the current input's outputs until an error or halt.
pub struct Run {
    vm: vm::Vm,
    stopped: bool,
}

impl Run {
    /// Starts the program over on `input`, keeping what `input` reads from.
    pub fn start(&mut self, input: Value) {
        self.vm.start(input.0);
        self.stopped = false;
    }

    /// Gives `input` and `inputs` something to read, and `next_input` too.
    pub fn set_inputs(&mut self, inputs: Inputs) {
        self.vm.ctx.inputs = Some(inputs.0);
    }

    /// Prints `debug` messages with `style`'s options, on one line; compact by default.
    pub fn set_debug_style(&mut self, style: &Style) {
        self.vm.ctx.debug_style = style.flat().0;
        self.vm.ctx.out_style = style.0.clone();
    }

    /// The next value from the inputs that the program hasn't read itself, or jq's parse error text.
    pub fn next_input(&mut self) -> Option<Result<Value, String>> {
        match self.vm.ctx.inputs.as_mut() {
            Some(src) => match src.next_input() {
                Some(Ok(v)) => Some(Ok(Value(v))),
                Some(Err(e)) => Some(Err(text_of(&e))),
                None => None,
            },
            None => None,
        }
    }

    /// How many input files couldn't be read; jq stops at the first and exits with 2.
    pub fn input_failures(&self) -> u32 {
        match self.vm.ctx.inputs.as_ref() {
            Some(s) => s.failures(),
            None => 0,
        }
    }

    /// Whether the inputs are used up, reading ahead as far as needed to tell; false when unsure.
    pub fn inputs_finished(&mut self) -> bool {
        match self.vm.ctx.inputs.as_mut() {
            Some(s) => s.finished(),
            None => false,
        }
    }

    /// Where the inputs are, as `file:line` for error reports, or `<unknown>`.
    pub fn input_position(&self) -> String {
        match self.vm.ctx.inputs.as_ref() {
            Some(s) => s.position(),
            None => "<unknown>".to_string(),
        }
    }

    /// Whether the program halted; jq then reads no more inputs.
    pub fn halted(&self) -> bool {
        self.vm.halted
    }

    /// Holds an extra reference to `input` so it is not freed piece by piece when the run ends.
    /// The machine lets go of it before it changes the input in place.
    pub fn hold_input(&mut self, input: Option<&Value>) {
        self.vm.ctx.set_keep(input.map(|v| v.0.clone()));
        self.vm.ctx.held = None;
        self.vm.ctx.spare = None;
    }

    /// Keeps a result after it is written, if nothing else holds it, so `leak_held_input` can skip
    /// freeing it; the next kept result frees this one.
    #[inline]
    pub fn keep_result(&mut self, v: Value) {
        let alone = match &v.0 {
            value::Value::Arr(a) => Rc::strong_count(a) == 1,
            value::Value::Obj(m) => Rc::strong_count(m) == 1,
            _ => false,
        };
        if alone {
            self.vm.ctx.spare = Some(v.0);
        }
    }

    /// Never frees the held input, or what the run kept; for a process that is about to exit.
    pub fn leak_held_input(&mut self) {
        std::mem::forget(self.vm.ctx.take_keep());
        std::mem::forget(self.vm.ctx.held.take());
        std::mem::forget(self.vm.ctx.spare.take());
    }
}

impl Iterator for Run {
    type Item = Result<Value, Error>;

    fn next(&mut self) -> Option<Result<Value, Error>> {
        if self.stopped {
            return None;
        }
        match self.vm.next() {
            Some(vm::Step::Out(v)) => Some(Ok(Value(v))),
            Some(vm::Step::Err(e)) => {
                self.stopped = true;
                Some(Err(Error::Raised(Value(e))))
            }
            Some(vm::Step::Halt(code, msg)) => {
                self.stopped = true;
                self.vm.halted = true;
                Some(Err(Error::Halt(code, msg.map(Value))))
            }
            None => {
                self.stopped = true;
                None
            }
        }
    }
}

/// Runs jq's `--run-tests` over `args` (a file and `--skip N` / `--take N`), printing as jq does; gives the exit code.
pub fn run_tests(args: &[String], lib_paths: Vec<String>) -> i32 {
    testrun::run(args, lib_paths)
}

/// Reads a file whole, failing with jq's message for it.
pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
    io::read_file(path)
}

/// An OS error as jq words it, without Rust's "(os error N)".
pub fn os_error_text(e: &std::io::Error) -> String {
    io::os_error_text(e)
}

/// Text from bytes that may not be UTF-8, with bad bytes replaced as jq replaces them.
pub fn text_from_bytes(bytes: Vec<u8>) -> String {
    json::utf8_lossy(bytes)
}
