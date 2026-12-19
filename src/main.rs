//! rjq: a jq-compatible JSON processor, written in Rattle. The CLI on top of the rjq library.

use rjq::{Colors, CompileError, Error, InputOptions, Inputs, Kind, Options, Program, Run, Style, Value};
use std::io::Write;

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
    let mut opts = Options::new();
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
                opts.positional(Value::from_string(a));
            } else if json_mode {
                match Value::parse(&a) {
                    Ok(v) => opts.positional(v),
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
                    opts.arg(&argv[i + 1], &argv[i + 2]);
                    i += 2;
                }
                "argjson" => {
                    if i + 2 >= argv.len() {
                        die("jq: --argjson takes two parameters (e.g. --argjson varname text)");
                    }
                    if opts.argjson(&argv[i + 1], &argv[i + 2]).is_err() {
                        die("jq: invalid JSON text passed to --argjson");
                    }
                    i += 2;
                }
                "rawfile" | "slurpfile" => {
                    let raw = long == "rawfile";
                    if i + 2 >= argv.len() {
                        die(&format!("jq: --{} takes two parameters (e.g. --{} varname filename)", long, long));
                    }
                    if !opts.has_named(&argv[i + 1]) {
                        match load_file(&argv[i + 2], raw) {
                            Ok(v) => opts.named(&argv[i + 1], v),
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
                    println!("jq-{}", rjq::VERSION);
                    return OK;
                }
                "build-configuration" => {
                    println!("{}", rjq::BUILD_CONFIGURATION);
                    return OK;
                }
                "run-tests" => {
                    let rest: Vec<String> = argv[i + 1..].to_vec();
                    return rjq::run_tests(&rest, lib_paths.unwrap_or_default());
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
                    println!("jq-{}", rjq::VERSION);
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
    let mut colors = Colors::jq_default();
    if let Ok(spec) = std::env::var("JQ_COLORS") {
        match Colors::parse(&spec) {
            Some(c) => colors = c,
            None => eprintln!("Failed to set $JQ_COLORS"),
        }
    }
    let lib_paths = lib_paths.unwrap_or_else(|| vec!["~/.jq".to_string(), "$ORIGIN/../lib/jq".to_string(), "$ORIGIN/../lib".to_string()]);
    let origin = origin_dir();

    let (src, prog_dir) = if f.from_file {
        match rjq::read_file(&program) {
            Ok(b) => {
                let dir = std::path::Path::new(&program).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| ".".to_string());
                (rjq::text_from_bytes(b), if dir.is_empty() { ".".to_string() } else { dir })
            }
            Err(e) => {
                eprintln!("jq: {}", e);
                return ERROR_SYSTEM;
            }
        }
    } else {
        (program.clone(), ".".to_string())
    };
    for p in lib_paths.iter() {
        opts.library_path(p);
    }
    opts.origin(&origin);
    opts.program_dir(&prog_dir);
    let compiled = match Program::compile(&src, &opts) {
        Ok(c) => c,
        Err(errs) => {
            eprint!("{}", CompileError::report(&errs, &src));
            return ERROR_COMPILE;
        }
    };
    if f.disasm {
        print!("{}", compiled.disasm());
        println!();
    }

    let layout = if f.dump & TAB != 0 {
        Style::tabs()
    } else if f.dump & PRETTY != 0 {
        Style::pretty(((f.dump >> 8) & 7) as usize)
    } else {
        Style::compact()
    };
    let style = layout.sort_keys(f.sort_keys).ascii(f.ascii).colors(if color { Some(colors) } else { None });
    let raw_ascii = Style::compact().ascii(true);

    if files.is_empty() {
        files.push("-".to_string());
    }
    let input_opts = InputOptions { raw: f.raw_input, slurp: f.slurp, stream: f.stream, seq: f.seq, stream_errors: f.stream_errors, strict: f.strict };
    let mut machine = compiled.runner();
    machine.set_inputs(Inputs::files(files, &input_opts));
    machine.set_debug_style(&style);

    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 16, stdout.lock());
    let mut ret = OK_NO_OUTPUT;
    let mut last_result: i32 = -1;
    // The last input outlives its run and is never freed: freeing a big document piece by piece
    // just before exit costs up to a third of the run.
    if f.null_input {
        ret = process(&mut machine, Value::null(), &f, &style, &raw_ascii, &mut out);
    } else {
        loop {
            if machine.input_failures() != 0 {
                break;
            }
            match machine.next_input() {
                Some(Ok(v)) => {
                    machine.hold_input(Some(&v));
                    ret = process(&mut machine, v, &f, &style, &raw_ascii, &mut out);
                    if ret <= 0 && ret != OK_NO_OUTPUT {
                        last_result = if ret != OK_NULL_KIND { 1 } else { 0 };
                    }
                    if machine.halted() {
                        break;
                    }
                    if !machine.inputs_finished() {
                        machine.hold_input(None);
                    }
                }
                Some(Err(m)) => {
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
    if machine.input_failures() != 0 {
        ret = ERROR_SYSTEM;
    }
    if out.flush().is_err() {
        eprintln!("jq: error: writing output failed: Broken pipe");
        ret = ERROR_SYSTEM;
    }
    machine.leak_held_input();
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
    let bytes = rjq::read_file(path)?;
    if raw {
        return Ok(Value::from_string(rjq::text_from_bytes(bytes)));
    }
    Ok(Value::array(Value::parse_all_bytes(&bytes)?))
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

fn process<W: Write>(machine: &mut Run, input: Value, f: &Flags, style: &Style, raw_ascii: &Style, out: &mut W) -> i32 {
    let mut ret = OK_NO_OUTPUT;
    machine.start(input);
    let mut buf = String::new();
    while let Some(step) = machine.next() {
        match step {
            Ok(v) => {
                buf.clear();
                if f.raw_output && v.kind() == Kind::String {
                    let s = v.as_str().unwrap_or("");
                    if f.ascii {
                        if v.write_json(raw_ascii, &mut buf, out).is_err() {
                            return ERROR_SYSTEM;
                        }
                    } else if f.raw_output0 && s.contains('\0') {
                        let _ = out.flush();
                        eprintln!("jq: error (at {}): Cannot dump a string containing NUL with --raw-output0 option", machine.input_position());
                        return ERROR_UNKNOWN;
                    } else if out.write_all(s.as_bytes()).is_err() {
                        // Written directly: copying a large string into the buffer would double memory.
                        return ERROR_SYSTEM;
                    }
                    ret = OK;
                } else {
                    ret = if matches!(v.kind(), Kind::False | Kind::Null) { OK_NULL_KIND } else { OK };
                    if f.seq {
                        buf.push('\u{1e}');
                    }
                    if v.write_json(style, &mut buf, out).is_err() {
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
            Err(e @ Error::Raised(_)) => {
                let _ = out.flush();
                eprint!("{}", e.report(&machine.input_position()));
                return ERROR_UNKNOWN;
            }
            Err(Error::Halt(code, msg)) => {
                let _ = out.flush();
                match msg {
                    Some(v) if v.kind() == Kind::String => {
                        let _ = std::io::stderr().write_all(v.as_str().unwrap_or("").as_bytes());
                    }
                    Some(v) if v.kind() == Kind::Null => {}
                    None => {}
                    Some(v) => eprintln!("{}", v.to_json(&Style::compact())),
                }
                return code;
            }
        }
    }
    ret
}
