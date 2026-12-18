//! `--run-tests`: jq's test-file format and output, after jq_test.c.

use crate::builtins::Ctx;
use crate::json;
use crate::program;
use crate::value::{equal, Value};
use crate::vm::{Step, Vm};
use std::io::BufRead;

fn skipline(s: &str) -> bool {
    let t = s.trim_start_matches([' ', '\t']);
    t.is_empty() || t.starts_with('#') || t == "\n"
}

pub fn run(args: &[String], lib_paths: Vec<String>) -> i32 {
    let mut skip: i64 = -1;
    let mut take: i64 = -1;
    let mut file: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--skip" => {
                skip = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(0);
                i += 1;
            }
            "--take" => {
                take = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(0);
                i += 1;
            }
            f => file = Some(f.to_string()),
        }
        i += 1;
    }
    let lines: Vec<String> = match &file {
        Some(f) => match std::fs::File::open(f) {
            Ok(h) => std::io::BufReader::new(h).lines().map(|l| l.unwrap_or_default()).collect(),
            Err(e) => {
                eprintln!("fopen: {}", crate::io::os_error_text(&e));
                return 1;
            }
        },
        None => std::io::stdin().lock().lines().map(|l| l.unwrap_or_default()).collect(),
    };
    let skipped = if skip > 0 { skip } else { 0 };
    let opts = program::Options { lib_paths, origin: String::new(), prog_dir: ".".to_string() };
    let (mut tests, mut passed, mut invalid) = (0i64, 0i64, 0i64);
    let mut must_fail = false;
    let mut check_msg = false;
    let mut n = 0usize;
    let next = |n: &mut usize| -> Option<String> {
        if *n < lines.len() {
            *n += 1;
            Some(lines[*n - 1].clone())
        } else {
            None
        }
    };
    loop {
        let prog = match next(&mut n) {
            Some(p) => p,
            None => break,
        };
        if skipline(&prog) {
            continue;
        }
        if prog == "%%FAIL" || prog == "%%FAIL IGNORE MSG" {
            must_fail = true;
            check_msg = prog == "%%FAIL";
            continue;
        }
        if skip > 0 {
            skip -= 1;
            while let Some(l) = next(&mut n) {
                if skipline(&l) {
                    break;
                }
            }
            must_fail = false;
            continue;
        } else if skip == 0 {
            println!("Skipped {} tests", skipped);
            skip = -1;
        }
        if take > 0 {
            take -= 1;
        } else if take == 0 {
            println!("Hit the number of tests limit ({}), breaking", tests);
            break;
        }
        tests += 1;
        let lineno = n;
        println!("Test #{}: '{}' at line number {}", tests + skipped, prog, lineno);
        let compiled = program::compile(&prog, &[], &opts);
        if must_fail {
            must_fail = false;
            match compiled {
                Ok(_) => {
                    println!("*** Test program compiled successfully, but should fail at line number {}: {}", lineno, prog);
                    invalid += 1;
                    while let Some(l) = next(&mut n) {
                        if skipline(&l) {
                            break;
                        }
                    }
                }
                Err(errs) => {
                    let report = program::report(&errs, &prog);
                    // jq's test harness keeps only the last error it was sent.
                    let last = match report.rfind("jq: error") {
                        Some(i) => report[i..].to_string(),
                        None => report.clone(),
                    };
                    let mut rest: &str = &last;
                    let mut pass = true;
                    while let Some(l) = next(&mut n) {
                        if skipline(&l) {
                            break;
                        }
                        if check_msg && pass {
                            if !rest.starts_with(l.as_str()) {
                                let first = rest.split('\n').next().unwrap_or("");
                                println!("*** Erroneous program failed with '{}', but expected '{}' at line number {}: {}", first, l, n, prog);
                                pass = false;
                                continue;
                            }
                            rest = &rest[l.len()..];
                            if rest.starts_with('\n') {
                                rest = &rest[1..];
                            }
                        }
                    }
                    if pass {
                        passed += 1;
                    } else {
                        invalid += 1;
                    }
                }
            }
            continue;
        }
        let c = match compiled {
            Ok(c) => c,
            Err(errs) => {
                eprint!("{}", program::report(&errs, &prog));
                println!("*** Test program failed to compile at line {}: {}", lineno, prog);
                invalid += 1;
                while let Some(l) = next(&mut n) {
                    if skipline(&l) {
                        break;
                    }
                }
                continue;
            }
        };
        let input_line = match next(&mut n) {
            Some(l) => l,
            None => {
                invalid += 1;
                break;
            }
        };
        let input = match json::parse_one(&input_line) {
            Ok(v) => v,
            Err(_) => {
                println!("*** Input is invalid on line {}: {}", n, input_line);
                invalid += 1;
                while let Some(l) = next(&mut n) {
                    if skipline(&l) {
                        break;
                    }
                }
                continue;
            }
        };
        let mut ctx = Ctx::new();
        ctx.search_list = opts.lib_paths.clone();
        let mut vm = Vm::new(c.prog.clone(), c.globals.clone(), ctx);
        vm.start(input);
        let mut pass = true;
        let mut ended = false;
        while let Some(l) = next(&mut n) {
            if skipline(&l) {
                break;
            }
            let expected = match json::parse_one(&l) {
                Ok(v) => v,
                Err(_) => {
                    println!("*** Expected result is invalid on line {}: {}", n, l);
                    pass = false;
                    continue;
                }
            };
            if ended || !pass {
                continue;
            }
            match vm.next() {
                Some(Step::Out(actual)) => {
                    if !equal(&expected, &actual) {
                        println!("*** Expected {}, but got {} for test at line number {}: {}", json::to_json(&expected), json::to_json(&actual), n, prog);
                        pass = false;
                    }
                }
                Some(Step::Err(e)) => {
                    println!("*** Insufficient results for test at line number {}: {} (error: {})", n, prog, json::to_json(&e));
                    pass = false;
                    ended = true;
                }
                _ => {
                    println!("*** Insufficient results for test at line number {}: {}", n, prog);
                    pass = false;
                    ended = true;
                }
            }
        }
        if pass {
            if let Some(Step::Out(extra)) = vm.next() {
                println!("*** Superfluous result: {} for test at line number {}, {}", json::to_json(&extra), n, prog);
                pass = false;
            }
        }
        if pass {
            passed += 1;
        } else {
            invalid += 1;
        }
    }
    let _ = invalid;
    println!("{} of {} tests passed ({} malformed, {} skipped)", passed, tests, 0, skipped);
    if passed != tests {
        1
    } else {
        0
    }
}

pub fn value_text(v: &Value) -> String {
    json::to_json(v)
}
