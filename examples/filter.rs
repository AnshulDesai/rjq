//! Runs a jq program over JSON read from stdin, using only rjq's public API: `filter PROGRAM [NAME VALUE]...`.

use rjq::{CompileError, Error, Options, Program, Style, Value};
use std::io::{Read, Write};

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 || args.len() % 2 != 0 {
        eprintln!("usage: filter PROGRAM [NAME VALUE]...");
        return 2;
    }
    let mut opts = Options::new();
    let mut i = 2;
    while i + 1 < args.len() {
        opts.arg(&args[i], &args[i + 1]);
        i += 2;
    }
    let prog = match Program::compile(&args[1], &opts) {
        Ok(p) => p,
        Err(errs) => {
            eprint!("{}", CompileError::report(&errs, &args[1]));
            return 3;
        }
    };
    let mut text = String::new();
    if std::io::stdin().read_to_string(&mut text).is_err() {
        eprintln!("filter: stdin is not UTF-8");
        return 2;
    }
    let inputs = match Value::parse_all(&text) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("jq: parse error: {}", e);
            return 2;
        }
    };
    let style = Style::pretty(2);
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for input in inputs {
        for result in prog.run(input) {
            match result {
                Ok(v) => {
                    let _ = writeln!(out, "{}", v.to_json(&style));
                }
                Err(Error::Halt(code, _)) => return code,
                Err(e) => {
                    let _ = out.flush();
                    eprint!("{}", e.report("<unknown>"));
                    return 5;
                }
            }
        }
    }
    0
}
