//! rjq: a jq-compatible JSON processor, written in Rattle.

mod ast;
mod builtins;
mod compile;
mod io;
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

use builtins::Ctx;
use std::io::Write;
use std::rc::Rc;
use value::{Map, Value};

pub const VERSION: &str = "1.8.1";

const OK: i32 = 0;
const OK_NULL_KIND: i32 = -1;
const ERROR_SYSTEM: i32 = 2;
const ERROR_COMPILE: i32 = 3;
const OK_NO_OUTPUT: i32 = -4;
const ERROR_UNKNOWN: i32 = 5;

#[derive(Default)]
struct Flags {
    slurp: bool,
    raw_output: bool,
    raw_output0: bool,
    join: bool,
    ascii: bool,
    color: bool,
    no_color: bool,
    unbuffered: bool,
    sort_keys: bool,
    raw_input: bool,
    null_input: bool,
    from_file: bool,
    /// jq's dumpopts bits: PRETTY = 1, TAB = 64, indent width in bits 8-10.
    dump: u32,
    seq: bool,
    stream: bool,
    stream_errors: bool,
    exit_status: bool,
    strict: bool,
    disasm: bool,
}

const PRETTY: u32 = 1;
const TAB: u32 = 64;

// jq's JV_PRINT_INDENT_FLAGS: -1 (or out of range) means tabs.
fn indent_flags(n: i64) -> u32 {
    if !(0..=7).contains(&n) {
        TAB | PRETTY
    } else {
        ((n as u32) << 8) | PRETTY
    }
}

fn die(msg: &str) -> ! {
    eprintln!("{}", msg);
    eprintln!("Use jq --help for help with command-line options,\nor see the jq manpage, or online docs  at https://jqlang.org");
    std::process::exit(2);
}

fn usage(code: i32) -> ! {
    let text = include_str!("usage.txt");
    if code == 0 {
        print!("{}", text);
    } else {
        eprint!("{}", text);
    }
    std::process::exit(code);
}

// jq's isoptish: `-` then `-` or a letter, so `-1` and `-.` are programs.
fn is_optish(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() > 1 && b[0] == b'-' && (b[1] == b'-' || b[1].is_ascii_alphabetic())
}

// Parsing, compiling and printing recurse once per nesting level; jq's parser allows about 5000.
const STACK_SIZE: usize = 1 << 30;

fn main() {
    let worker = std::thread::Builder::new().stack_size(STACK_SIZE).spawn(run);
    let code = match worker {
        Ok(h) => h.join().unwrap_or(5),
        Err(_) => run(),
    };
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}

fn run() -> i32 {
    let argv: Vec<String> = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect();
    let mut f = Flags { dump: indent_flags(2), ..Flags::default() };
    let mut program: Option<String> = None;
    let mut files: Vec<String> = Vec::new();
    let mut positional: Vec<Value> = Vec::new();
    let mut named = Map::new();
    let mut lib_paths: Option<Vec<String>> = None;
    let mut strings_mode = false;
    let mut json_mode = false;
    let mut args_done = false;
    let mut i = 1;
    while i < argv.len() {
        let a = argv[i].clone();
        if args_done || !is_optish(&a) {
            if program.is_none() {
                program = Some(a);
            } else if strings_mode {
                positional.push(Value::string(a));
            } else if json_mode {
                match json::parse_one(&a) {
                    Ok(v) => positional.push(v),
                    Err(_) => die("jq: invalid JSON text passed to --jsonargs"),
                }
            } else {
                files.push(a);
            }
            i += 1;
            continue;
        }
        if a == "--" {
            args_done = true;
            i += 1;
            continue;
        }
        if let Some(long) = a.strip_prefix("--") {
            match long {
                "slurp" => f.slurp = true,
                "strict" => f.strict = true,
                "raw-output" => f.raw_output = true,
                "raw-output0" => {
                    f.raw_output = true;
                    f.join = true;
                    f.raw_output0 = true;
                }
                "join-output" => {
                    f.raw_output = true;
                    f.join = true;
                }
                "compact-output" => f.dump &= !(TAB | indent_flags(7)),
                "color-output" => f.color = true,
                "monochrome-output" => f.no_color = true,
                "ascii-output" => f.ascii = true,
                "unbuffered" => f.unbuffered = true,
                "sort-keys" => f.sort_keys = true,
                "raw-input" => f.raw_input = true,
                "null-input" => f.null_input = true,
                "from-file" => f.from_file = true,
                "binary" => {}
                "tab" => {
                    f.dump &= !indent_flags(7);
                    f.dump |= TAB | PRETTY;
                }
                "indent" => {
                    if i + 1 >= argv.len() {
                        die("jq: --indent takes one parameter");
                    }
                    let n = argv[i + 1].as_str();
                    let ok = !n.is_empty() && !n.starts_with(char::is_whitespace);
                    match n.parse::<i64>() {
                        Ok(v) if ok && (-1..=7).contains(&v) => {
                            f.dump &= !(TAB | indent_flags(7));
                            f.dump |= indent_flags(v);
                        }
                        _ => die("jq: --indent takes a number between -1 and 7"),
                    }
                    i += 1;
                }
                "seq" => f.seq = true,
                "stream" => f.stream = true,
                "stream-errors" => {
                    f.stream = true;
                    f.stream_errors = true;
                }
                "exit-status" => f.exit_status = true,
                "args" => {
                    strings_mode = true;
                    json_mode = false;
                }
                "jsonargs" => {
                    strings_mode = false;
                    json_mode = true;
                }
                "arg" => {
                    if i + 2 >= argv.len() {
                        die("jq: --arg takes two parameters (e.g. --arg varname value)");
                    }
                    if !named.contains_key(&argv[i + 1]) {
                        named.insert(Rc::new(argv[i + 1].clone()), Value::str(&argv[i + 2]));
                    }
                    i += 2;
                }
                "argjson" => {
                    if i + 2 >= argv.len() {
                        die("jq: --argjson takes two parameters (e.g. --argjson varname text)");
                    }
                    if !named.contains_key(&argv[i + 1]) {
                        match json::parse_one(&argv[i + 2]) {
                            Ok(v) => named.insert(Rc::new(argv[i + 1].clone()), v),
                            Err(_) => die("jq: invalid JSON text passed to --argjson"),
                        }
                    }
                    i += 2;
                }
                "rawfile" | "slurpfile" => {
                    let raw = long == "rawfile";
                    if i + 2 >= argv.len() {
                        die(&format!("jq: --{} takes two parameters (e.g. --{} varname filename)", long, long));
                    }
                    if !named.contains_key(&argv[i + 1]) {
                        match load_file(&argv[i + 2], raw) {
                            Ok(v) => named.insert(Rc::new(argv[i + 1].clone()), v),
                            Err(e) => {
                                eprintln!("jq: Bad JSON in --{} {} {}: {}", long, argv[i + 1], argv[i + 2], e);
                                return ERROR_SYSTEM;
                            }
                        }
                    }
                    i += 2;
                }
                "library-path" => {
                    if i + 1 >= argv.len() {
                        die("-L takes a parameter: (e.g. -L /search/path or -L/search/path)");
                    }
                    lib_paths.get_or_insert_with(Vec::new).push(argv[i + 1].clone());
                    i += 1;
                }
                "help" => usage(0),
                "version" => {
                    println!("jq-{}", VERSION);
                    return OK;
                }
                "build-configuration" => {
                    println!("rjq (Rattle)");
                    return OK;
                }
                "run-tests" => {
                    let rest: Vec<String> = argv[i + 1..].to_vec();
                    return testrun::run(&rest, lib_paths.unwrap_or_default());
                }
                "debug-dump-disasm" => f.disasm = true,
                "debug-trace" | "debug-trace=all" => {}
                _ => die(&format!("jq: Unknown option --{}", long)),
            }
            i += 1;
            continue;
        }
        let shorts: Vec<char> = a[1..].chars().collect();
        let mut k = 0;
        while k < shorts.len() {
            match shorts[k] {
                's' => f.slurp = true,
                'r' => f.raw_output = true,
                'j' => {
                    f.raw_output = true;
                    f.join = true;
                }
                'c' => f.dump &= !(TAB | indent_flags(7)),
                'C' => f.color = true,
                'M' => f.no_color = true,
                'a' => f.ascii = true,
                'S' => f.sort_keys = true,
                'R' => f.raw_input = true,
                'n' => f.null_input = true,
                'f' => f.from_file = true,
                'b' => {}
                'e' => f.exit_status = true,
                'h' => usage(0),
                'V' => {
                    println!("jq-{}", VERSION);
                    return OK;
                }
                'L' => {
                    let rest: String = shorts[k + 1..].iter().collect();
                    if !rest.is_empty() {
                        lib_paths.get_or_insert_with(Vec::new).push(rest);
                        k = shorts.len();
                        continue;
                    }
                    if i + 1 >= argv.len() {
                        die("-L takes a parameter: (e.g. -L /search/path or -L/search/path)");
                    }
                    lib_paths.get_or_insert_with(Vec::new).push(argv[i + 1].clone());
                    i += 1;
                }
                c => die(&format!("jq: Unknown option -{}", c)),
            }
            k += 1;
        }
        i += 1;
    }

    let stdout_tty = isatty(1);
    let stdin_tty = isatty(0);
    if program.is_none() && !f.from_file && (!stdout_tty || !stdin_tty) {
        program = Some(".".to_string());
    }
    let program = match program {
        Some(p) => p,
        None => usage(2),
    };
    let mut color = stdout_tty;
    if color {
        if let Ok(nc) = std::env::var("NO_COLOR") {
            if !nc.is_empty() {
                color = false;
            }
        }
    }
    if f.color {
        color = true;
    }
    if f.no_color {
        color = false;
    }
    let mut colors = json::Colors::default_set();
    if let Ok(spec) = std::env::var("JQ_COLORS") {
        match json::Colors::parse(&spec) {
            Some(c) => colors = c,
            None => eprintln!("Failed to set $JQ_COLORS"),
        }
    }
    let lib_paths = lib_paths.unwrap_or_else(|| vec!["~/.jq".to_string(), "$ORIGIN/../lib/jq".to_string(), "$ORIGIN/../lib".to_string()]);
    let origin = origin_dir();

    let (src, prog_dir) = if f.from_file {
        match io::read_file(&program) {
            Ok(b) => {
                let dir = std::path::Path::new(&program).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| ".".to_string());
                (json::utf8_lossy(b), if dir.is_empty() { ".".to_string() } else { dir })
            }
            Err(e) => {
                eprintln!("jq: {}", e);
                return ERROR_SYSTEM;
            }
        }
    } else {
        (program.clone(), ".".to_string())
    };
    let mut args_obj = Map::new();
    args_obj.insert(builtins::key("positional"), Value::arr(positional));
    args_obj.insert(builtins::key("named"), Value::obj(named.clone()));
    let mut vars: Vec<(String, Value)> = Vec::new();
    for (k, v) in named.entries() {
        vars.push((k.as_str().to_string(), v.clone()));
    }
    vars.push(("ARGS".to_string(), Value::obj(args_obj)));
    vars.push(("JQ_BUILD_CONFIGURATION".to_string(), Value::str("rjq (Rattle)")));

    let opts = program::Options { lib_paths: lib_paths.clone(), origin: origin.clone(), prog_dir };
    let compiled = match program::compile(&src, &vars, &opts) {
        Ok(c) => c,
        Err(errs) => {
            eprint!("{}", program::report(&errs, &src));
            return ERROR_COMPILE;
        }
    };
    if f.disasm {
        print!("{}", compile::disasm(&compiled.prog));
        println!();
    }

    let style = json::Style {
        pretty: f.dump & PRETTY != 0,
        indent: ((f.dump >> 8) & 7) as usize,
        tab: f.dump & TAB != 0,
        sort_keys: f.sort_keys,
        ascii: f.ascii,
        colors: if color { Some(colors) } else { None },
    };

    if files.is_empty() {
        files.push("-".to_string());
    }
    let inputs = io::Inputs::new(files, f.raw_input, f.slurp, f.stream, f.seq, f.stream_errors, f.strict);
    let mut ctx = Ctx::new();
    ctx.search_list = lib_paths.iter().map(|p| p.to_string()).collect();
    ctx.jq_origin = Value::str(&origin);
    ctx.prog_origin = Value::str(&std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default());
    ctx.module_meta = compiled.module_meta.clone();
    ctx.debug_style = json::Style { pretty: false, indent: 0, tab: false, ..style.clone() };
    ctx.inputs = Some(Box::new(inputs));
    let mut machine = vm::Vm::new(compiled.prog.clone(), compiled.globals.clone(), ctx);

    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 16, stdout.lock());
    let mut ret = OK_NO_OUTPUT;
    let mut last_result: i32 = -1;
    // The last input outlives its run and is never freed: freeing a big document piece by piece
    // just before exit costs up to a third of the run.
    if f.null_input {
        ret = process(&mut machine, Value::Null, &f, &style, &mut out);
    } else {
        loop {
            let failures = machine.ctx.inputs.as_ref().map(|s| s.failures()).unwrap_or(0);
            if failures != 0 {
                break;
            }
            let next = match machine.ctx.inputs.as_mut() {
                Some(src) => src.next_input(),
                None => None,
            };
            match next {
                Some(Ok(v)) => {
                    machine.ctx.set_keep(Some(v.clone()));
                    ret = process(&mut machine, v, &f, &style, &mut out);
                    if ret <= 0 && ret != OK_NO_OUTPUT {
                        last_result = if ret != OK_NULL_KIND { 1 } else { 0 };
                    }
                    if machine.halted {
                        break;
                    }
                    if !machine.ctx.inputs.as_mut().map(|s| s.finished()).unwrap_or(false) {
                        machine.ctx.set_keep(None);
                    }
                }
                Some(Err(e)) => {
                    let m = match e.as_str() {
                        Some(s) => s.to_string(),
                        None => json::to_json(&e),
                    };
                    let _ = out.flush();
                    if !f.seq {
                        ret = ERROR_UNKNOWN;
                        eprintln!("jq: parse error: {}", m);
                        break;
                    }
                    eprintln!("jq: ignoring parse error: {}", m);
                }
                None => break,
            }
        }
    }
    if machine.ctx.inputs.as_ref().map(|s| s.failures()).unwrap_or(0) != 0 {
        ret = ERROR_SYSTEM;
    }
    if out.flush().is_err() {
        eprintln!("jq: error: writing output failed: Broken pipe");
        ret = ERROR_SYSTEM;
    }
    std::mem::forget(machine.ctx.take_keep());
    if f.exit_status {
        if ret != OK_NO_OUTPUT {
            return ret.abs();
        }
        return match last_result {
            -1 => 4,
            0 => 1,
            _ => 0,
        };
    }
    if ret > 0 { ret } else { 0 }
}

fn load_file(path: &str, raw: bool) -> Result<Value, String> {
    let bytes = io::read_file(path)?;
    if raw {
        return Ok(Value::string(json::utf8_lossy(bytes)));
    }
    let mut p = json::Parser::new(false, false, false);
    p.feed(&bytes, true);
    let mut vals = Vec::new();
    while let Some(r) = p.next() {
        match r {
            json::Parsed::Value(v) => vals.push(v),
            json::Parsed::Error(e) => {
                return Err(match e.as_str() {
                    Some(s) => s.to_string(),
                    None => json::to_json(&e),
                })
            }
        }
    }
    Ok(Value::arr(vals))
}

fn origin_dir() -> String {
    match std::env::current_exe() {
        Ok(p) => p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

fn isatty(fd: i32) -> bool {
    use std::io::IsTerminal;
    match fd {
        0 => std::io::stdin().is_terminal(),
        _ => std::io::stdout().is_terminal(),
    }
}

fn process<W: Write>(machine: &mut vm::Vm, input: Value, f: &Flags, style: &json::Style, out: &mut W) -> i32 {
    let mut ret = OK_NO_OUTPUT;
    machine.start(input);
    let mut buf = String::new();
    loop {
        match machine.next() {
            Some(vm::Step::Out(v)) => {
                buf.clear();
                if f.raw_output && v.is_string() {
                    let s = v.as_str().unwrap_or("");
                    if f.ascii {
                        json::dump_string(s, true, &mut buf);
                    } else if f.raw_output0 && s.contains('\0') {
                        let _ = out.flush();
                        eprintln!("jq: error (at {}): Cannot dump a string containing NUL with --raw-output0 option", position(machine));
                        return ERROR_UNKNOWN;
                    } else if out.write_all(s.as_bytes()).is_err() {
                        // Written directly: copying a large string into the buffer would double memory.
                        return ERROR_SYSTEM;
                    }
                    ret = OK;
                } else {
                    ret = if matches!(v, Value::False | Value::Null) { OK_NULL_KIND } else { OK };
                    if f.seq {
                        buf.push('\u{1e}');
                    }
                    if json::dump_to(&v, style, &mut buf, out).is_err() {
                        return ERROR_SYSTEM;
                    }
                }
                if !f.join {
                    buf.push('\n');
                }
                if f.raw_output0 {
                    buf.push('\0');
                }
                if out.write_all(buf.as_bytes()).is_err() {
                    return ERROR_SYSTEM;
                }
                if f.unbuffered {
                    let _ = out.flush();
                }
            }
            Some(vm::Step::Err(e)) => {
                let _ = out.flush();
                let pos = position(machine);
                match &e {
                    Value::Str(_) | Value::Tiny(..) => eprintln!("jq: error (at {}): {}", pos, e.as_str().unwrap_or("")),
                    other => eprintln!("jq: error (at {}) (not a string): {}", pos, json::to_json(other)),
                }
                return ERROR_UNKNOWN;
            }
            Some(vm::Step::Halt(code, msg)) => {
                let _ = out.flush();
                machine.halted = true;
                match msg {
                    Some(v @ (Value::Str(_) | Value::Tiny(..))) => {
                        let _ = std::io::stderr().write_all(v.as_str().unwrap_or("").as_bytes());
                    }
                    Some(Value::Null) | None => {}
                    Some(v) => eprintln!("{}", json::to_json(&v)),
                }
                return code;
            }
            None => break,
        }
    }
    ret
}

fn position(machine: &vm::Vm) -> String {
    match machine.ctx.inputs.as_ref() {
        Some(s) => s.position(),
        None => "<unknown>".to_string(),
    }
}
