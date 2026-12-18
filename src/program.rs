//! Turns program text, builtins and modules into a runnable program.

use crate::ast::{FuncDef, Module};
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

fn lib_defs() -> Result<Vec<FuncDef>, String> {
    let mut src = String::from(builtins::EXTRA_JQ);
    src.push_str(builtins::BUILTIN_JQ);
    match parser::parse_library(&src) {
        Ok(m) => Ok(m.defs),
        Err(e) => Err(format!("builtin.jq: {} at byte {}", e.msg, e.pos)),
    }
}

/// Compiles `src` with the given global variables (names and values).
pub fn compile(src: &str, vars: &[(String, Value)], opts: &Options) -> Result<Compiled, Vec<CompileError>> {
    let module = match parser::parse_program(src) {
        Ok(m) => m,
        Err(e) => return Err(vec![CompileError { msg: e.msg, pos: Some(e.pos), len: e.len }]),
    };
    let mut c = Compiler::new();
    let mut names: Vec<String> = vec!["ENV".to_string(), "__prog_args".to_string()];
    let mut values: Vec<Value> = vec![builtins::env_object(), Value::arr(Vec::new())];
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
    let defs = match lib_defs() {
        Ok(d) => d,
        Err(e) => return Err(vec![CompileError { msg: e, pos: None, len: 0 }]),
    };
    c.builtin_list = builtin_list(&defs);
    if let Err(e) = c.add_defs(&defs) {
        return Err(vec![CompileError { msg: e, pos: None, len: 0 }]);
    }
    c.mark_user_start();
    if let Some(home) = home_jq() {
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
    if let Err(e) = c.add_defs(&module.defs) {
        return Err(vec![located(&c, e)]);
    }
    let body = match &module.body {
        Some(b) => b.clone(),
        None => return Err(vec![CompileError { msg: "Top-level program not given (try \".\")".to_string(), pos: None, len: 0 }]),
    };
    if let Err(e) = c.finish_main(&body, src) {
        return Err(vec![located(&c, e)]);
    }
    let globals = values;
    Ok(Compiled { prog: Rc::new(c.into_program(main)), globals, module_meta: meta })
}

// jq includes a ~/.jq file (not directory) into every program (jq#479).
fn home_jq() -> Option<Vec<FuncDef>> {
    let home = std::env::var("HOME").ok()?;
    let path = format!("{}/.jq", home);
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
fn builtin_list(defs: &[FuncDef]) -> Value {
    let mut names: Vec<String> = Vec::new();
    for d in defs {
        let n = format!("{}/{}", d.name, d.params.len());
        if !d.name.starts_with('_') && !names.contains(&n) {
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
    let path = find_module(name, "jq", &dirs).ok_or_else(|| format!("module not found: {}", name))?;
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

fn expand(dir: &str, origin: &str) -> String {
    if let Some(rest) = dir.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        return format!("{}/{}", home, rest);
    }
    if dir == "~" {
        return std::env::var("HOME").unwrap_or_default();
    }
    if let Some(rest) = dir.strip_prefix("$ORIGIN/") {
        return format!("{}/{}", origin, rest);
    }
    dir.to_string()
}

/// Finds `rel` (without extension) the way jq does: `rel.ext`, then `rel/last.ext`.
fn find_module(rel: &str, ext: &str, search: &[String]) -> Option<String> {
    let last = rel.rsplit('/').next().unwrap_or(rel);
    for dir in search {
        let a = format!("{}/{}.{}", dir, rel, ext);
        if std::path::Path::new(&a).is_file() {
            return Some(a);
        }
        let b = format!("{}/{}/{}.{}", dir, rel, last, ext);
        if std::path::Path::new(&b).is_file() {
            return Some(b);
        }
    }
    None
}

fn module_search(meta: &Option<Value>, here: &str, opts: &Options) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(Value::Obj(m)) = meta {
        match m.get("search") {
            Some(Value::Str(s)) => out.push(relative(s, here)),
            Some(Value::Arr(a)) => {
                for v in a.iter() {
                    if let Value::Str(s) = v {
                        out.push(relative(s, here));
                    }
                }
            }
            _ => {}
        }
    }
    for p in &opts.lib_paths {
        out.push(expand(p, &opts.origin));
    }
    out
}

fn relative(p: &str, here: &str) -> String {
    if p.starts_with('/') || p.starts_with('~') || p.starts_with("$ORIGIN") {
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
    for imp in &m.imports {
        let search = match &imp.meta {
            Some(_) => module_search(&imp.meta, here, opts),
            None => module_search(&None, here, opts),
        };
        if imp.is_data {
            let path = find_module(&imp.path, "json", &search).ok_or_else(|| format!("module not found: {}", imp.path))?;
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
            continue;
        }
        let path = find_module(&imp.path, "jq", &search).ok_or_else(|| format!("module not found: {}", imp.path))?;
        let bytes = crate::io::read_file(&path)?;
        let text = json::utf8_lossy(bytes);
        let sub = parser::parse_library(&text).map_err(|e| format!("{}: {}", path, e.msg))?;
        let dir = std::path::Path::new(&path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        load_imports(&sub, &dir, opts, loaded, data, meta, depth + 1)?;
        let info = describe_module(&sub);
        meta.push((imp.path.clone(), info));
        loaded.push((imp.alias.clone().unwrap_or_default(), sub));
    }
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

fn locate(src: &str, pos: usize) -> (usize, usize, String) {
    let pos = pos.min(src.len());
    let before = &src[..pos];
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = src[start..].find('\n').map(|i| start + i).unwrap_or(src.len());
    let col = src[start..pos].chars().count() + 1;
    (line, col, src[start..end].to_string())
}
