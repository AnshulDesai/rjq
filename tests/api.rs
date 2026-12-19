//! The library API, checked against what jq 1.8.1 prints.

use rjq::{CompileError, Error, Inputs, Kind, Options, Program, Style, Value};

fn outputs(src: &str, opts: &Options, input: Value) -> Vec<Result<Value, Error>> {
    let prog = match Program::compile(src, opts) {
        Ok(p) => p,
        Err(e) => panic!("{}", CompileError::report(&e, src)),
    };
    prog.run(input).collect()
}

fn json(text: &str) -> Value {
    Value::parse(text).expect("valid JSON")
}

fn compact(r: &Result<Value, Error>) -> String {
    match r {
        Ok(v) => v.to_json(&Style::compact()),
        Err(e) => e.report("<unknown>"),
    }
}

#[test]
fn compile_errors_match_jq() {
    let src = ".a.[";
    let errs = match Program::compile(src, &Options::new()) {
        Ok(_) => panic!("compiled"),
        Err(e) => e,
    };
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0].message(), "syntax error, unexpected end of file");
    let want = "jq: error: syntax error, unexpected end of file at <top-level>, line 1, column 4:\n    .a.[\n       ^\njq: 1 compile error\n";
    assert_eq!(CompileError::report(&errs, src), want);
    assert!(Program::compile("$nope", &Options::new()).is_err());
}

#[test]
fn multiple_outputs_in_order() {
    let got = outputs(".[] | . * 2, \"x\"", &Options::new(), json("[1, 2.5]"));
    let text: Vec<String> = got.iter().map(compact).collect();
    assert_eq!(text, vec!["2", "\"x\"", "5", "\"x\""]);
    assert!(outputs("empty", &Options::new(), Value::null()).is_empty());
}

#[test]
fn named_and_positional_args() {
    let mut opts = Options::new();
    opts.arg("x", "one");
    opts.arg("x", "ignored");
    opts.argjson("y", "{\"k\": [1, true]}").expect("valid JSON");
    assert!(opts.argjson("bad", "{").is_err());
    opts.positional(Value::number(7.0));
    opts.positional(Value::string("p"));
    let got = outputs("[$x, $y.k[1], $ARGS.named.x, $ARGS.positional]", &opts, Value::null());
    assert_eq!(got.iter().map(compact).collect::<Vec<_>>(), vec!["[\"one\",true,\"one\",[7,\"p\"]]"]);
}

#[test]
fn runtime_errors_stop_the_input() {
    let got = outputs("1, (.a | tonumber), 2", &Options::new(), json("{}"));
    assert_eq!(got.len(), 2);
    assert_eq!(compact(&got[0]), "1");
    assert_eq!(compact(&got[1]), "jq: error (at <unknown>): null (null) cannot be parsed as a number\n");
    let got = outputs("error", &Options::new(), json("{\"a\":\"x\"}"));
    assert_eq!(compact(&got[0]), "jq: error (at <unknown>) (not a string): {\"a\":\"x\"}\n");
    let got = outputs(".a", &Options::new(), Value::number(5.0));
    match &got[0] {
        Err(Error::Raised(v)) => assert_eq!(v.as_str(), Some("Cannot index number with string \"a\"")),
        _ => panic!("expected an error"),
    }
    let caught = outputs("try error(\"boom\") catch .", &Options::new(), Value::null());
    assert_eq!(caught.iter().map(compact).collect::<Vec<_>>(), vec!["\"boom\""]);
}

#[test]
fn halt_ends_the_run() {
    let prog = Program::compile("1, (\"bye\\n\" | halt_error(3)), 2", &Options::new()).ok().expect("compiles");
    let mut run = prog.run(Value::null());
    assert_eq!(run.next().map(|r| compact(&r)), Some("1".to_string()));
    match run.next() {
        Some(Err(e @ Error::Halt(3, _))) => assert_eq!(e.report("<unknown>"), "bye\n"),
        _ => panic!("expected a halt"),
    }
    assert!(run.next().is_none());
    assert!(run.halted());
}

#[test]
fn formatting_matches_jq() {
    let v = json("{\"b\":[1,{\"c\":\"é\"}],\"a\":1.000,\"n\":100000000000000000000}");
    let pretty = "{\n  \"b\": [\n    1,\n    {\n      \"c\": \"é\"\n    }\n  ],\n  \"a\": 1.000,\n  \"n\": 100000000000000000000\n}";
    assert_eq!(v.to_json(&Style::pretty(2)), pretty);
    let v = json("{\"b\":[1,{\"c\":\"é\"}],\"a\":1.000}");
    let tabs = "{\n\t\"a\": 1.000,\n\t\"b\": [\n\t\t1,\n\t\t{\n\t\t\t\"c\": \"\\u00e9\"\n\t\t}\n\t]\n}";
    assert_eq!(v.to_json(&Style::tabs().sort_keys(true).ascii(true)), tabs);
    assert_eq!(v.to_json(&Style::pretty(0)), "{\n\"b\": [\n1,\n{\n\"c\": \"é\"\n}\n],\n\"a\": 1.000\n}");
    assert_eq!(v.to_json(&Style::compact()), "{\"b\":[1,{\"c\":\"é\"}],\"a\":1.000}");
    let colored = Value::array(vec![Value::null()]).to_json(&Style::compact().colors(Some(rjq::Colors::jq_default())));
    assert_eq!(colored, "\u{1b}[1;39m[\u{1b}[0m\u{1b}[0;90mnull\u{1b}[0m\u{1b}[1;39m]\u{1b}[0m");
    let mut buf = String::new();
    let mut sink: Vec<u8> = Vec::new();
    Value::number(0.1).write_json(&Style::compact(), &mut buf, &mut sink).expect("writes");
    assert_eq!(format!("{}{}", String::from_utf8_lossy(&sink), buf), "0.1");
}

#[test]
fn parse_all_and_its_errors() {
    let vals = Value::parse_all("{\"a\":1} 2 \"s\"").expect("parses");
    assert_eq!(vals.len(), 3);
    assert_eq!(vals[1], Value::number(2.0));
    assert_eq!(Value::parse_all("[1,").err(), Some("Unfinished JSON term at EOF at line 1, column 3".to_string()));
    assert!(Value::parse("1 2").is_err());
}

#[test]
fn values_build_and_inspect() {
    let v = Value::object(vec![("a".to_string(), Value::bool(true)), ("b".to_string(), Value::array(vec![Value::from_string("s".to_string())])), ("a".to_string(), Value::number(1.5))]);
    assert_eq!(v.kind(), Kind::Object);
    assert_eq!(v.to_json(&Style::compact()), "{\"a\":1.5,\"b\":[\"s\"]}");
    assert_eq!(v.get("a").and_then(|x| x.as_f64()), Some(1.5));
    assert_eq!(v.get("b").and_then(|x| x.index(0)).and_then(|x| x.as_str().map(|s| s.to_string())), Some("s".to_string()));
    assert_eq!(v.entries().map(|e| e.len()), Some(2));
    assert_eq!(v.len(), Some(2));
    assert_eq!(Value::bool(false).as_bool(), Some(false));
    assert!(!Value::null().is_truthy());
    assert_eq!(Value::number(1.0).type_name(), "number");
    assert_eq!(json("{\"x\":1,\"y\":2}"), json("{\"y\":2,\"x\":1.0}"));
}

#[test]
fn inputs_feed_input_and_inputs() {
    let prog = Program::compile("[., input, [inputs]]", &Options::new()).ok().expect("compiles");
    let mut run = prog.runner();
    run.set_inputs(Inputs::values(vec![Value::number(1.0), Value::number(2.0), Value::number(3.0), Value::number(4.0)]));
    let first = run.next_input().expect("an input").expect("a value");
    run.start(first);
    let got: Vec<String> = run.by_ref().map(|r| compact(&r)).collect();
    assert_eq!(got, vec!["[1,2,[3,4]]"]);
    assert!(run.next_input().is_none());
    assert!(run.inputs_finished());
}

#[test]
fn runs_reuse_one_program() {
    let prog = Program::compile(".x + 1", &Options::new()).ok().expect("compiles");
    for n in 0..3 {
        let input = Value::object(vec![("x".to_string(), Value::number(n as f64))]);
        let got: Vec<String> = prog.run(input).map(|r| compact(&r)).collect();
        assert_eq!(got, vec![format!("{}", n + 1)]);
    }
}
