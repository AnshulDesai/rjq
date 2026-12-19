//! Turns program text, builtins and modules into a runnable program.

use crate::ast::{Ast, FuncDef, Module};
use crate::builtins;
use crate::compile::{Compiler, Program};
use crate::json;
use crate::parser;
use crate::value::Value;
use std::rc::Rc;

/// A compile error, placed in the source as jq reports it.
pub struct CompileError {
    pub msg: String,
    pub pos: Option<usize>,
    pub len: usize,
}

pub struct Options {
    pub lib_paths: Vec<String>,
    pub origin: String,
    pub prog_dir: String,
}

pub struct Compiled {
    pub prog: Rc<Program>,
    pub globals: Vec<Value>,
    pub module_meta: Vec<(String, Value)>,
}

/// One top-level definition of the builtin library, as source text not yet parsed.
pub struct LibDef {
    pub name: String,
    pub arity: usize,
    pub text: &'static str,
    /// Whether `builtins` lists it; jaq's extras are left out.
    pub listed: bool,
}

/// Splits jq's builtin library at each line that starts with `def `; nested ones are indented.
pub fn lib_index() -> Vec<LibDef> {
    let mut out = Vec::new();
    index_into(builtins::EXTRA_JQ, true, &mut out);
    index_into(builtins::BUILTIN_JQ, true, &mut out);
    out
}

// Whether `name` is one of jaq's builtins defined in jq; only then is that library indexed.
fn jaq_def(name: &str) -> bool {
    let src = crate::jaq::JAQ_JQ;
    if name.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(at) = src[from..].find(name) {
        let i = from + at;
        let after = src.as_bytes().get(i + name.len()).copied();
        if src[..i].ends_with("def ") && (i == 4 || src[..i - 4].ends_with('\n')) && matches!(after, Some(b':') | Some(b'(')) {
            return true;
        }
        from = i + name.len();
    }
    false
}

fn index_into(src: &'static str, listed: bool, out: &mut Vec<LibDef>) {
    let mut starts = Vec::new();
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if (i == 0 || b[i - 1] == b'\n') && src[i..].starts_with("def ") {
            starts.push(i);
        }
        i += 1;
    }
    let mut k = 0;
    while k < starts.len() {
        let end = if k + 1 < starts.len() { starts[k + 1] } else { src.len() };
        let text = &src[starts[k]..end];
        let (name, arity) = header(text);
        out.push(LibDef { name, arity, text, listed });
        k += 1;
    }
}

// `def name(a; $b):` gives ("name", 2); parameters hold no brackets.
fn header(text: &str) -> (String, usize) {
    let rest = &text[4..];
    let rb = rest.as_bytes();
    let mut n = 0;
    while n < rb.len() && (rb[n].is_ascii_alphanumeric() || rb[n] == b'_') {
        n += 1;
    }
    let after = rest[n..].trim_start();
    let arity = if after.starts_with('(') {
        match after.find(')') {
            Some(close) => after[..close].matches(';').count() + 1,
            None => 0,
        }
    } else {
        0
    };
    (rest[..n].to_string(), arity)
}

fn parse_lib_def(d: &LibDef) -> Result<Vec<FuncDef>, String> {
    match parser::parse_library(d.text) {
        Ok(m) => Ok(m.defs),
        Err(e) => Err(format!("builtin.jq: {} in {}", e.msg, d.name)),
    }
}

/// The builtin definitions that `wanted` reaches, parsed, in library order.
fn needed(lib: &[LibDef], mut wanted: Vec<(String, usize)>) -> Result<Vec<FuncDef>, String> {
    let mut parsed: Vec<Option<Vec<FuncDef>>> = Vec::new();
    for _ in lib {
        parsed.push(None);
    }
    while let Some((name, arity)) = wanted.pop() {
        // The compiler may swap these calls for the named ones (see Compiler::call_func).
        if name == "sub" {
            wanted.push(("_lsub".to_string(), arity));
        } else if name == "gsub" {
            wanted.push(("_lgsub".to_string(), arity));
        }
        for (i, d) in lib.iter().enumerate() {
            if parsed[i].is_none() && d.name == name && d.arity == arity {
                let defs = parse_lib_def(d)?;
                for f in &defs {
                    crate::names::calls(&f.body, &mut wanted);
                }
                parsed[i] = Some(defs);
            }
        }
    }
    let mut out = Vec::new();
    for p in parsed.into_iter().flatten() {
        out.extend(p);
    }
    Ok(out)
}
/// Compiles `src` with the given global variables (names and values).
pub fn compile(src: &str, vars: &[(String, Value)], opts: &Options) -> Result<Compiled, Vec<CompileError>> {
    let syntax = crate::syntax::check(src);
    if !syntax.is_empty() {
        let mut errs = Vec::new();
        for e in syntax {
            errs.push(CompileError { msg: e.msg, pos: Some(e.start), len: underline(src, e.start, e.end) });
        }
        return Err(errs);
    }
    let module = match parser::parse_program(src) {
        Ok(m) => m,
        Err(e) => return Err(vec![CompileError { msg: e.msg, pos: Some(e.pos), len: e.len }]),
    };
    let body = match &module.body {
        Some(b) => b.clone(),
        None => return Err(vec![CompileError { msg: "Top-level program not given (try \".\")".to_string(), pos: None, len: 0 }]),
    };
    let mut c = Compiler::new();
    let mut names: Vec<String> = vec!["ENV".to_string(), "__prog_args".to_string()];
    let mut values: Vec<Value> = vec![Value::Null, Value::arr(Vec::new())];
    for (n, v) in vars {
        names.push(n.clone());
        values.push(v.clone());
    }
    let mut meta = Vec::new();
    let mut data_vars: Vec<(String, Value)> = Vec::new();
    let mut loaded: Vec<(String, Module)> = Vec::new();
    if let Err(e) = load_imports(&module, &opts.prog_dir, opts, &mut loaded, &mut data_vars, &mut meta, 0) {
        return Err(vec![CompileError { msg: e, pos: None, len: 0 }]);
    }
    for (n, v) in &data_vars {
        names.push(n.clone());
        values.push(v.clone());
    }
    let main = c.begin_main(&names);
    let mut lib = lib_index();
    let home = home_jq();
    let mut user: Vec<&Ast> = vec![&body];
    for d in module.defs.iter().chain(home.iter().flatten()) {
        user.push(&d.body);
    }
    for (_, m) in &loaded {
        for d in &m.defs {
            user.push(&d.body);
        }
    }
    let mut wanted = Vec::new();
    let mut env = false;
    for a in &user {
        crate::names::calls(a, &mut wanted);
        env = env || crate::names::reads_var(a, "ENV");
    }
    if env {
        values[0] = builtins::env_object();
    }
    if wanted.iter().any(|(n, _)| jaq_def(n)) {
        index_into(crate::jaq::JAQ_JQ, false, &mut lib);
    }
    if wanted.iter().any(|(n, a)| n == "builtins" && *a == 0) {
        c.builtin_list = builtin_list(&lib);
    }
    // Only builtins the program can reach get parsed and compiled; the rest would be dead code.
    let defs = match needed(&lib, wanted) {
        Ok(d) => d,
        Err(e) => return Err(vec![CompileError { msg: e, pos: None, len: 0 }]),
    };
    if let Err(e) = c.add_defs(&defs) {
        return Err(vec![CompileError { msg: e, pos: None, len: 0 }]);
    }
    c.mark_user_start();
    if let Some(home) = home {
        if let Err(e) = c.add_defs(&home) {
            return Err(vec![CompileError { msg: e, pos: None, len: 0 }]);
        }
    }
    for (alias, m) in &loaded {
        let from = c.def_count();
        if let Err(e) = c.add_defs(&m.defs) {
            return Err(vec![CompileError { msg: e, pos: None, len: 0 }]);
        }
        if !alias.is_empty() {
            c.alias_defs(alias, from);
            c.drop_defs(from, true);
        }
    }
    let undefined = crate::names::check(&c, &module.defs, &body);
    if !undefined.is_empty() {
        let mut errs = Vec::new();
        for e in undefined {
            errs.push(CompileError { msg: e.msg, pos: e.pos, len: e.len });
        }
        return Err(errs);
    }
    // Like jq, drop definitions the program never refers to.
    let kept = crate::names::kept(&module.defs, &body);
    let mut defs = Vec::new();
    for (i, d) in module.defs.iter().enumerate() {
        if kept[i] {
            defs.push(d.clone());
        }
    }
    if let Err(e) = c.add_defs(&defs) {
        return Err(vec![located(&c, e)]);
    }
    if let Err(e) = c.finish_main(&body, src) {
        return Err(vec![located(&c, e)]);
    }
    let globals = values;
    Ok(Compiled { prog: Rc::new(c.into_program(main)), globals, module_meta: meta })
}

// jq includes a ~/.jq file (not directory) into every program (jq#479).
fn home_jq() -> Option<Vec<FuncDef>> {
    let path = format!("{}/.jq", home_dir()?);
    if !std::fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    parser::parse_library(&text).ok().map(|m| m.defs)
}

fn located(c: &Compiler, msg: String) -> CompileError {
    match c.err_at {
        Some((pos, len)) => CompileError { msg, pos: Some(pos), len },
        None => CompileError { msg, pos: None, len: 0 },
    }
}

/// `builtins`: every builtin as "name/arity", hiding internal `_` names.
fn builtin_list(lib: &[LibDef]) -> Value {
    let mut names: Vec<String> = Vec::new();
    for d in lib {
        let n = format!("{}/{}", d.name, d.arity);
        if d.listed && !d.name.starts_with('_') && !names.contains(&n) {
            names.push(n);
        }
    }
    for n in builtins::names() {
        if !names.contains(&n) {
            names.push(n);
        }
    }
    for n in ["empty/0", "path/1", "range/2", "builtins/0", "input_filename/0", "$__loc__/0"] {
        let n = n.to_string();
        if !names.contains(&n) && !n.starts_with('$') {
            names.push(n);
        }
    }
    Value::arr(names.into_iter().map(Value::string).collect())
}

/// `modulemeta`: loads a module by name and describes it, as jq does at run time.
pub fn module_meta(name: &str, search: &[String], origin: &str) -> Result<Value, String> {
    let opts = Options { lib_paths: search.to_vec(), origin: origin.to_string(), prog_dir: ".".to_string() };
    let dirs = module_search(&None, ".", &opts);
    let path = find_module(name, "jq", &dirs)?;
    let bytes = crate::io::read_file(&path)?;
    let text = json::utf8_lossy(bytes);
    let m = parser::parse_library(&text).map_err(|e| format!("{}: {}", path, e.msg))?;
    Ok(describe_module(&m))
}

fn describe_module(m: &Module) -> Value {
    let mut info = match &m.meta {
        Some(Value::Obj(o)) => o.as_ref().clone(),
        _ => crate::value::Map::new(),
    };
    let mut deps = Vec::new();
    for d in &m.imports {
        let mut dm = match &d.meta {
            Some(Value::Obj(o)) => o.as_ref().clone(),
            _ => crate::value::Map::new(),
        };
        if let Some(a) = &d.alias {
            dm.insert(builtins::key("as"), Value::str(a));
        }
        dm.insert(builtins::key("is_data"), Value::from_bool(d.is_data));
        dm.insert(builtins::key("relpath"), Value::str(&d.path));
        deps.push(Value::obj(dm));
    }
    info.insert(builtins::key("deps"), Value::arr(deps));
    let mut defs = Vec::new();
    for d in &m.defs {
        defs.push(Value::string(format!("{}/{}", d.name, d.params.len())));
    }
    info.insert(builtins::key("defs"), Value::arr(defs));
    Value::obj(info)
}

// jq's get_home: $HOME, then on Windows %USERPROFILE% or %HOMEDRIVE%%HOMEPATH%.
fn home_dir() -> Option<String> {
    let var = |k: &str| std::env::var_os(k).map(|v| v.to_string_lossy().into_owned());
    if let Some(h) = var("HOME") {
        return Some(h);
    }
    if !cfg!(windows) {
        return None;
    }
    if let Some(h) = var("USERPROFILE") {
        return Some(h);
    }
    let path = var("HOMEPATH")?;
    Some(format!("{}{}", var("HOMEDRIVE").unwrap_or_default(), path))
}

// jq's expand_path: `~/` becomes $HOME, or an error naming the path when HOME is unset.
fn expand(dir: &str, origin: &str) -> Result<String, String> {
    if let Some(rest) = dir.strip_prefix("~/") {
        return match home_dir() {
            Some(h) => Ok(format!("{}/{}", h, rest)),
            None => Err(format!("Could not expand {}. (Could not find home directory.)", dir)),
        };
    }
    if let Some(rest) = dir.strip_prefix("$ORIGIN/") {
        return Ok(format!("{}/{}", origin, rest));
    }
    Ok(dir.to_string())
}

/// Finds `rel` (without extension) the way jq does: `rel.ext`, `rel/jq/main.ext`, then `rel/last.ext`.
fn find_module(rel: &str, ext: &str, search: &Search) -> Result<String, String> {
    validate_relpath(rel)?;
    let last = rel.rsplit('/').next().unwrap_or(rel);
    for dir in &search.dirs {
        if dir.is_empty() {
            continue;
        }
        for cand in [format!("{}/{}.{}", dir, rel, ext), format!("{}/{}/jq/main.{}", dir, rel, ext), format!("{}/{}/{}.{}", dir, rel, last, ext)] {
            if std::path::Path::new(&cand).exists() {
                return Ok(cand);
            }
        }
    }
    Err(match &search.err {
        Some(e) => format!("module not found: {} ({})", rel, e),
        None => format!("module not found: {}", rel),
    })
}

// jq's validate_relpath.
fn validate_relpath(rel: &str) -> Result<(), String> {
    if rel.contains('\\') {
        return Err(format!("Modules must be named by relative paths using '/', not '\\' ({})", rel));
    }
    let parts: Vec<&str> = rel.split('/').collect();
    for (i, p) in parts.iter().enumerate() {
        if *p == ".." {
            return Err(format!("Relative paths to modules may not traverse to parent directories ({})", rel));
        }
        if i > 0 && parts[i - 1] == *p {
            return Err(format!("module names must not have equal consecutive components: {}", rel));
        }
    }
    Ok(())
}

/// A module search path, and the last path in it that couldn't be expanded.
struct Search {
    dirs: Vec<String>,
    err: Option<String>,
}

fn module_search(meta: &Option<Value>, here: &str, opts: &Options) -> Search {
    let mut raw = Vec::new();
    if let Some(Value::Obj(m)) = meta {
        match m.get("search") {
            Some(Value::Arr(a)) => {
                for v in a.iter() {
                    if let Some(s) = v.as_str() {
                        raw.push(relative(s, here));
                    }
                }
            }
            Some(v) if v.is_string() => raw.push(relative(v.as_str().unwrap_or(""), here)),
            _ => {}
        }
    }
    for p in &opts.lib_paths {
        raw.push(p.clone());
    }
    let mut out = Search { dirs: Vec::new(), err: None };
    for p in &raw {
        match expand(p, &opts.origin) {
            Ok(d) => out.dirs.push(d),
            Err(e) => out.err = Some(e),
        }
    }
    out
}

fn relative(p: &str, here: &str) -> String {
    if p.starts_with('/') || p.starts_with('~') || p.starts_with("$ORIGIN") || std::path::Path::new(p).is_absolute() {
        p.to_string()
    } else {
        format!("{}/{}", here, p)
    }
}

fn load_imports(
    m: &Module,
    here: &str,
    opts: &Options,
    loaded: &mut Vec<(String, Module)>,
    data: &mut Vec<(String, Value)>,
    meta: &mut Vec<(String, Value)>,
    depth: usize,
) -> Result<(), String> {
    if depth > 64 {
        return Err("module import depth exceeded".to_string());
    }
    // jq resolves imports last to first, so its errors come in that order; bindings keep source order.
    let mut units = Vec::new();
    let mut i = m.imports.len();
    while i > 0 {
        i -= 1;
        let mut u = (Vec::new(), Vec::new(), Vec::new());
        load_one(&m.imports[i], here, opts, &mut u.0, &mut u.1, &mut u.2, depth)?;
        units.push(u);
    }
    while let Some((l, d, mt)) = units.pop() {
        loaded.extend(l);
        data.extend(d);
        meta.extend(mt);
    }
    Ok(())
}

// jq's linker ends its messages with a newline of its own, so a blank line follows them.
fn linker(e: String) -> String {
    e + "\n"
}

fn load_one(
    imp: &crate::ast::Import,
    here: &str,
    opts: &Options,
    loaded: &mut Vec<(String, Module)>,
    data: &mut Vec<(String, Value)>,
    meta: &mut Vec<(String, Value)>,
    depth: usize,
) -> Result<(), String> {
    let search = match &imp.meta {
        Some(_) => module_search(&imp.meta, here, opts),
        None => module_search(&None, here, opts),
    };
    if imp.is_data {
        let path = find_module(&imp.path, "json", &search).map_err(linker)?;
        let bytes = crate::io::read_file(&path)?;
        let text = json::utf8_lossy(bytes);
        let mut p = json::Parser::new(false, false, false);
        p.feed(text.as_bytes(), true);
        let mut vals = Vec::new();
        while let Some(r) = p.next() {
            match r {
                json::Parsed::Value(v) => vals.push(v),
                json::Parsed::Error(e) => return Err(format!("{}: {}", path, json::to_json(&e))),
            }
        }
        let name = imp.alias.clone().unwrap_or_default();
        let last = name.rsplit("::").next().unwrap_or(&name).to_string();
        data.push((format!("{}::{}", name, last), Value::arr(vals.clone())));
        data.push((name, Value::arr(vals)));
        return Ok(());
    }
    let path = find_module(&imp.path, "jq", &search).map_err(linker)?;
    let bytes = crate::io::read_file(&path)?;
    let text = json::utf8_lossy(bytes);
    let sub = parser::parse_library(&text).map_err(|e| format!("{}: {}", path, e.msg))?;
    let dir = std::path::Path::new(&path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    load_imports(&sub, &dir, opts, loaded, data, meta, depth + 1)?;
    let info = describe_module(&sub);
    meta.push((imp.path.clone(), info));
    loaded.push((imp.alias.clone().unwrap_or_default(), sub));
    Ok(())
}

/// Formats compile errors as jq prints them.
pub fn report(errors: &[CompileError], src: &str) -> String {
    let mut out = String::new();
    for e in errors {
        match e.pos {
            Some(pos) => {
                let (line, col, text) = locate(src, pos);
                out.push_str(&format!("jq: error: {} at <top-level>, line {}, column {}:\n    {}\n    {}{}\n", e.msg, line, col, text, " ".repeat(col - 1), "^".repeat(e.len.max(1))));
            }
            None => out.push_str(&format!("jq: error: {}\n", e.msg)),
        }
    }
    let n = errors.len();
    out.push_str(&format!("jq: {} compile error{}\n", n, if n == 1 { "" } else { "s" }));
    out
}

/// How many carets jq's locfile_locate draws under `start..end`: the span, cut at the end of its first line.
fn underline(src: &str, start: usize, end: usize) -> usize {
    let b = src.as_bytes();
    let mut line_end = start.min(b.len());
    while line_end < b.len() && b[line_end] != b'\n' {
        line_end += 1;
    }
    let stop = end.min(line_end.max(start + 1));
    stop.saturating_sub(start)
}

fn locate(src: &str, pos: usize) -> (usize, usize, String) {
    let b = src.as_bytes();
    let pos = pos.min(b.len());
    let mut line = 1;
    let mut start = 0;
    let mut i = 0;
    while i < pos {
        if b[i] == b'\n' {
            line += 1;
            start = i + 1;
        }
        i += 1;
    }
    let mut end = start;
    while end < b.len() && b[end] != b'\n' {
        end += 1;
    }
    (line, pos - start + 1, String::from_utf8_lossy(&b[start..end]).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jaq_defs_found_by_name() {
        assert!(jaq_def("isboolean") && jaq_def("tocbor") && jaq_def("split_") && jaq_def("decode_base64"));
        assert!(!jaq_def("split") && !jaq_def("from") && !jaq_def("is") && !jaq_def("_from"));
    }

    #[test]
    fn lib_index_matches_full_parse() {
        let mut src = String::from(builtins::EXTRA_JQ);
        src.push_str(builtins::BUILTIN_JQ);
        src.push_str(crate::jaq::JAQ_JQ);
        let full = parser::parse_library(&src).ok().expect("builtin.jq parses").defs;
        let mut lib = lib_index();
        index_into(crate::jaq::JAQ_JQ, false, &mut lib);
        assert_eq!(full.len(), lib.len());
        for (f, d) in full.iter().zip(lib.iter()) {
            assert_eq!((f.name.as_str(), f.params.len()), (d.name.as_str(), d.arity));
            let one = parse_lib_def(d).ok().expect("chunk parses");
            assert_eq!(one.len(), 1);
            assert_eq!(one[0].name, f.name);
        }
    }
}
