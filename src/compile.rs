//! Compiles the AST to backtracking bytecode, following jq's compile.c code shapes.

use crate::ast::*;
use crate::builtins;
use crate::value::{Map, Value};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub enum Insn {
    Dup,
    /// `Dup` where the lower copy is only a placeholder, so it is null.
    DupNull,
    Pop,
    LoadK(Value),
    SubexpBegin,
    SubexpEnd,
    Index(bool),
    SliceIndex(bool),
    Each(bool),
    Fork(usize),
    /// A fork whose saved state has null on top: the value is only a placeholder there.
    ForkNull(usize),
    Backtrack,
    Jump(usize),
    JumpF(usize),
    StoreV(usize),
    /// Stores a `?//` variable, and clears it again when backtracked past.
    StoreVN(usize),
    LoadV(usize, usize),
    /// A subexpression that only loads a variable: puts it under the top.
    UnderV(usize, usize),
    /// A subexpression that only loads a constant: puts it under the top.
    UnderK(Value),
    /// A two-argument operator such as `+`: see `builtins::call2`.
    Binop(usize),
    LoadVN(usize, usize),
    Append(usize),
    Insert,
    Range,
    /// `..` (false) or `paths` (true) outside path expressions, as one generator.
    Walk(bool),
    Native(usize, usize),
    Call(usize, usize, Rc<Vec<Arg>>),
    CallParam(usize, usize),
    Ret,
    TryBegin(usize),
    TryEnd,
    PathBegin,
    PathEnd,
    GenLabel(usize),
    LabelCheck(usize),
    Raise,
    DestructureAlt(usize),
    Output,
    Empty,
    /// `p |= f` for a constant path `p`: path, slots, delete arm. See `Vm::mod_put`.
    ModGet(Value, usize, usize),
    /// `.[] |= f`: checks the container, then `EachModNext` starts each element.
    EachModStart(usize),
    EachModNext(usize, usize, usize),
    /// First output of `f`: path (null for `.[]`), slots, where to go next.
    ModPut(Value, usize, usize),
    /// `f` had no output: path, slots, where to go next.
    ModDel(Value, usize, usize),
    ModEnd(usize),
}

/// A filter argument: a lambda in the caller's frame, or a parameter passed through.
#[derive(Clone, Debug)]
pub enum Arg {
    Lambda(usize),
    Param(usize, usize),
}

#[derive(Clone, Debug)]
pub struct Func {
    pub name: String,
    pub code: Vec<Insn>,
    pub nlocals: usize,
    pub nparams: usize,
}

pub struct Program {
    pub funcs: Vec<Func>,
    pub main: usize,
    /// Global variable slots of the main frame, by name.
    pub globals: Vec<(String, usize)>,
    /// Index of the first function that isn't from builtin.jq.
    pub user_from: usize,
}

#[derive(Clone)]
struct Def {
    name: String,
    arity: usize,
    func: usize,
}

struct Scope {
    func: usize,
    vars: Vec<(String, usize)>,
    params: Vec<String>,
    defs: Vec<Def>,
}

pub struct Compiler {
    funcs: Vec<Func>,
    scopes: Vec<Scope>,
    pub file: String,
    src: String,
    cur_pos: Option<usize>,
    /// Where the last error points: byte offset and length.
    pub err_at: Option<(usize, usize)>,
    pub builtin_list: Value,
    user_from: usize,
    /// builtin.jq's `_modify`, which `|=` on simple paths skips.
    modify_fn: Option<usize>,
}

pub type CResult<T> = Result<T, String>;

impl Compiler {
    pub fn new() -> Compiler {
        Compiler { funcs: Vec::new(), scopes: Vec::new(), file: "<top-level>".to_string(), src: String::new(), cur_pos: None, err_at: None, builtin_list: Value::arr(Vec::new()), user_from: 0, modify_fn: None }
    }

    fn fail(&mut self, msg: String, len: usize) -> String {
        if self.err_at.is_none() {
            self.err_at = self.cur_pos.map(|p| (p, len));
        }
        msg
    }

    fn new_func(&mut self, name: &str, nparams: usize) -> usize {
        self.funcs.push(Func { name: name.to_string(), code: Vec::new(), nlocals: 0, nparams });
        self.funcs.len() - 1
    }

    fn cur(&mut self) -> &mut Scope {
        let n = self.scopes.len() - 1;
        &mut self.scopes[n]
    }

    fn code(&mut self) -> &mut Vec<Insn> {
        let f = self.cur().func;
        &mut self.funcs[f].code
    }

    fn emit(&mut self, i: Insn) -> usize {
        let c = self.code();
        c.push(i);
        c.len() - 1
    }

    fn here(&mut self) -> usize {
        self.code().len()
    }

    fn patch(&mut self, at: usize, target: usize) {
        let c = self.code();
        c[at] = match &c[at] {
            Insn::Fork(_) => Insn::Fork(target),
            Insn::ForkNull(_) => Insn::ForkNull(target),
            Insn::Jump(_) => Insn::Jump(target),
            Insn::JumpF(_) => Insn::JumpF(target),
            Insn::TryBegin(_) => Insn::TryBegin(target),
            Insn::DestructureAlt(_) => Insn::DestructureAlt(target),
            other => other.clone(),
        };
    }

    fn fresh_var(&mut self) -> usize {
        let f = self.cur().func;
        let slot = self.funcs[f].nlocals;
        self.funcs[f].nlocals += 1;
        slot
    }

    fn bind_var(&mut self, name: &str) -> usize {
        let slot = self.fresh_var();
        self.cur().vars.push((name.to_string(), slot));
        slot
    }

    fn lookup_var(&self, name: &str) -> Option<(usize, usize)> {
        let mut level = 0;
        let mut i = self.scopes.len();
        while i > 0 {
            i -= 1;
            let s = &self.scopes[i];
            let mut j = s.vars.len();
            while j > 0 {
                j -= 1;
                if s.vars[j].0 == name {
                    return Some((level, s.vars[j].1));
                }
            }
            level += 1;
        }
        None
    }

    /// Starts the main frame, holding builtins and globals.
    pub fn begin_main(&mut self, globals: &[String]) -> usize {
        let f = self.new_func("main", 0);
        self.scopes.push(Scope { func: f, vars: Vec::new(), params: Vec::new(), defs: Vec::new() });
        for g in globals {
            self.bind_var(g);
        }
        f
    }

    /// Whether a builtin, imported or `~/.jq` function `name/arity` is defined.
    pub fn has_global_fn(&self, name: &str, arity: usize) -> bool {
        self.resolve(name, arity).is_some() || builtins::lookup(name, arity).is_some() || is_special(name, arity)
    }

    /// Whether a global variable such as `$ENV` or one from `--arg` is defined.
    pub fn has_global_var(&self, name: &str) -> bool {
        self.lookup_var(name).is_some()
    }

    pub fn globals(&self) -> Vec<(String, usize)> {
        self.scopes[0].vars.clone()
    }

    pub fn add_defs(&mut self, defs: &[FuncDef]) -> CResult<()> {
        for d in defs {
            self.funcdef(d)?;
        }
        Ok(())
    }

    /// Defines `ns::name` aliases for a module's definitions.
    pub fn alias_defs(&mut self, ns: &str, from: usize) {
        let defs: Vec<Def> = self.cur().defs[from..].to_vec();
        for d in defs {
            self.cur().defs.push(Def { name: format!("{}::{}", ns, d.name), arity: d.arity, func: d.func });
        }
    }

    /// Marks where builtin functions end, for `--debug-dump-disasm`.
    pub fn mark_user_start(&mut self) {
        self.user_from = self.funcs.len();
    }

    pub fn def_count(&mut self) -> usize {
        self.cur().defs.len()
    }

    pub fn drop_defs(&mut self, from: usize, keep_qualified: bool) {
        let defs: Vec<Def> = self.cur().defs.drain(from..).collect();
        if keep_qualified {
            for d in defs {
                if d.name.contains("::") {
                    self.cur().defs.push(d);
                }
            }
        }
    }

    pub fn finish_main(&mut self, body: &Ast, src: &str) -> CResult<()> {
        self.src = src.to_string();
        self.compile(body)?;
        self.emit(Insn::Output);
        Ok(())
    }

    pub fn into_program(self, main: usize) -> Program {
        let globals = self.scopes[0].vars.clone();
        Program { funcs: self.funcs, main, globals, user_from: self.user_from }
    }

    fn funcdef(&mut self, d: &FuncDef) -> CResult<()> {
        let f = self.new_func(&d.name, d.params.len());
        if d.name == "_modify" && d.params.len() == 2 && self.modify_fn.is_none() {
            self.modify_fn = Some(f);
        }
        self.cur().defs.push(Def { name: d.name.clone(), arity: d.params.len(), func: f });
        let mut params = Vec::new();
        for p in &d.params {
            params.push(match p {
                Param::Filter(n) | Param::Value(n) => n.clone(),
            });
        }
        self.scopes.push(Scope { func: f, vars: Vec::new(), params, defs: Vec::new() });
        let mut body = d.body.clone();
        let mut i = d.params.len();
        while i > 0 {
            i -= 1;
            if let Param::Value(n) = &d.params[i] {
                body = Ast::Bind(Box::new(Ast::Call(n.clone(), Vec::new(), 0)), vec![Pattern::Var(n.clone())], Box::new(body));
            }
        }
        let r = self.compile(&body);
        self.emit(Insn::Ret);
        self.scopes.pop();
        r
    }

    fn lambda(&mut self, body: &Ast) -> CResult<Arg> {
        if let Ast::Call(name, args, _) = body {
            if args.is_empty() {
                if let Some(Resolved::Param(level, idx)) = self.resolve(name, 0) {
                    return Ok(Arg::Param(level, idx));
                }
            }
        }
        let f = self.new_func("lambda", 0);
        self.scopes.push(Scope { func: f, vars: Vec::new(), params: Vec::new(), defs: Vec::new() });
        let r = self.compile(body);
        self.emit(Insn::Ret);
        self.scopes.pop();
        r?;
        Ok(Arg::Lambda(f))
    }

    fn resolve(&self, name: &str, arity: usize) -> Option<Resolved> {
        let mut level = 0;
        let mut i = self.scopes.len();
        while i > 0 {
            i -= 1;
            let s = &self.scopes[i];
            let mut j = s.defs.len();
            while j > 0 {
                j -= 1;
                if s.defs[j].name == name && s.defs[j].arity == arity {
                    return Some(Resolved::Func(s.defs[j].func, level));
                }
            }
            if arity == 0 {
                let mut k = s.params.len();
                while k > 0 {
                    k -= 1;
                    if s.params[k] == name {
                        return Some(Resolved::Param(level, k));
                    }
                }
            }
            level += 1;
        }
        None
    }

    fn line_of(&self, pos: usize) -> usize {
        let mut line = 1;
        for (i, b) in self.src.bytes().enumerate() {
            if i >= pos {
                break;
            }
            if b == b'\n' {
                line += 1;
            }
        }
        line
    }

    fn subexp(&mut self, a: &Ast) -> CResult<()> {
        let at = self.emit(Insn::SubexpBegin);
        self.compile(a)?;
        // Short forms for `.`, a variable and a constant; nothing jumps into them.
        let c = self.code();
        if c.len() == at + 1 {
            c[at] = Insn::Dup;
            return Ok(());
        }
        if c.len() == at + 2 {
            let short = match &c[at + 1] {
                Insn::LoadV(l, s) => Some(Insn::UnderV(*l, *s)),
                Insn::LoadK(k) => Some(Insn::UnderK(k.clone())),
                _ => None,
            };
            if let Some(i) = short {
                c.truncate(at);
                c.push(i);
                return Ok(());
            }
        }
        self.emit(Insn::SubexpEnd);
        Ok(())
    }

    fn native(&mut self, name: &str, args: &[&Ast]) -> CResult<()> {
        let id = match builtins::lookup(name, args.len()) {
            Some(id) => id,
            None => return Err(self.fail(format!("{}/{} is not defined", name, args.len()), name.len())),
        };
        let mut i = args.len();
        while i > 0 {
            i -= 1;
            self.subexp(args[i])?;
        }
        if args.len() == 2 && builtins::is_binop(id) {
            self.emit(Insn::Binop(id));
        } else {
            self.emit(Insn::Native(id, args.len()));
        }
        Ok(())
    }

    fn call_func(&mut self, name: &str, args: &[Ast]) -> CResult<()> {
        if name == "_modify" && args.len() == 2 {
            if let Some(Resolved::Func(f, level)) = self.resolve(name, 2) {
                if Some(f) == self.modify_fn && self.fast_modify(&args[0], &args[1], level)? {
                    return Ok(());
                }
            }
        }
        match self.resolve(name, args.len()) {
            Some(Resolved::Param(level, idx)) => {
                self.emit(Insn::CallParam(level, idx));
                Ok(())
            }
            Some(Resolved::Func(f, level)) => {
                if f < self.user_from && (name == "sub" || name == "gsub") && args.len() >= 2 && is_const_str(&args[1]) {
                    return self.call_func(if name == "sub" { "_lsub" } else { "_lgsub" }, args);
                }
                let mut cargs = Vec::new();
                for a in args {
                    cargs.push(self.lambda(a)?);
                }
                self.emit(Insn::Call(f, level, Rc::new(cargs)));
                Ok(())
            }
            None => self.special(name, args),
        }
    }

    /// `lhs |= rhs` without builtin.jq's `_modify` when `lhs` is `.[]` or a constant path.
    /// Inside `path(...)` it still runs `_modify`, so path errors match jq.
    fn fast_modify(&mut self, lhs: &Ast, rhs: &Ast, level: usize) -> CResult<bool> {
        let each = matches!(strip(lhs), Ast::Each(t) if matches!(strip(t), Ast::Identity));
        let path = if each { None } else { const_path(lhs) };
        if !each && path.is_none() {
            return Ok(false);
        }
        let tracking = builtins::lookup("_tracking", 0).ok_or("_tracking/0 is not defined")?;
        self.emit(Insn::Dup);
        self.emit(Insn::Native(tracking, 0));
        let jf = self.emit(Insn::JumpF(0));
        self.emit(Insn::Pop);
        let f = self.modify_fn.unwrap_or(0);
        let cargs = vec![self.lambda(lhs)?, self.lambda(rhs)?];
        self.emit(Insn::Call(f, level, Rc::new(cargs)));
        let j = self.emit(Insn::Jump(0));
        let fast = self.here();
        self.patch(jf, fast);
        self.emit(Insn::Pop);
        let slot = self.fresh_var();
        let mut i = 1;
        while i < MOD_SLOTS {
            self.fresh_var();
            i += 1;
        }
        let (start, key) = match path {
            Some(p) => (self.emit(Insn::ModGet(p.clone(), slot, 0)), p),
            None => {
                self.emit(Insn::EachModStart(slot));
                (self.emit(Insn::EachModNext(slot, 0, 0)), Value::Null)
            }
        };
        self.compile(rhs)?;
        let put = self.emit(Insn::ModPut(key.clone(), slot, 0));
        let none = self.emit(Insn::ModDel(key.clone(), slot, 0));
        let fin = self.emit(Insn::ModEnd(slot));
        let next = if each { start } else { fin };
        self.code()[put] = Insn::ModPut(key.clone(), slot, next);
        self.code()[none] = Insn::ModDel(key.clone(), slot, next);
        self.code()[start] = match key {
            Value::Null => Insn::EachModNext(slot, fin, none),
            p => Insn::ModGet(p, slot, none),
        };
        let end = self.here();
        self.patch(j, end);
        Ok(true)
    }

    fn special(&mut self, name: &str, args: &[Ast]) -> CResult<()> {
        match (name, args.len()) {
            ("empty", 0) => {
                self.emit(Insn::Backtrack);
                Ok(())
            }
            ("path", 1) => {
                self.emit(Insn::PathBegin);
                self.compile(&args[0])?;
                self.emit(Insn::PathEnd);
                Ok(())
            }
            ("_recurse", 0) | ("_paths", 0) => {
                self.emit(Insn::Walk(name == "_paths"));
                Ok(())
            }
            ("builtins", 0) => {
                let list = self.builtin_list.clone();
                self.emit(Insn::LoadK(list));
                Ok(())
            }
            ("range", 2) => {
                self.subexp(&args[0])?;
                self.subexp(&args[1])?;
                self.emit(Insn::Range);
                Ok(())
            }
            _ => {
                let refs: Vec<&Ast> = args.iter().collect();
                self.native(name, &refs)
            }
        }
    }

    /// jq rejects a constant non-string object key at compile time.
    fn check_key(&mut self, k: &Ast) -> CResult<()> {
        let (pos, inner) = match k {
            Ast::Pos(p, inner) => (Some(*p), &**inner),
            other => (None, other),
        };
        if let Some(v) = crate::parser::jq_const(inner, &self.src, 0, &self.file) {
            if !v.is_string() {
                if pos.is_some() {
                    self.cur_pos = pos;
                }
                let len = crate::json::to_json(&v).len();
                return Err(self.fail(format!("Cannot use {} ({}) as object key", v.type_name(), builtins::trunc(&v)), len));
            }
        }
        Ok(())
    }

    fn compile(&mut self, a: &Ast) -> CResult<()> {
        match a {
            Ast::Pos(p, inner) | Ast::Located(p, _, inner) => {
                let old = self.cur_pos;
                self.cur_pos = Some(*p);
                self.compile(inner)?;
                self.cur_pos = old;
            }
            Ast::Identity => {}
            Ast::Recurse => self.call_func("recurse", &[])?,
            Ast::Literal(v) => {
                self.emit(Insn::LoadK(v.clone()));
            }
            Ast::Str(fmt, parts) => self.string(fmt, parts)?,
            Ast::Format(f) => self.format(f)?,
            Ast::Opt(inner) => self.optional(inner)?,
            Ast::Index(t, k) => {
                self.subexp(k)?;
                self.compile(t)?;
                self.emit(Insn::Index(false));
            }
            Ast::Slice(t, from, to) => {
                match from {
                    Some(f) => self.subexp(f)?,
                    None => self.subexp(&Ast::Literal(Value::Null))?,
                }
                match to {
                    Some(t) => self.subexp(t)?,
                    None => self.subexp(&Ast::Literal(Value::Null))?,
                }
                self.compile(t)?;
                self.emit(Insn::SliceIndex(false));
            }
            Ast::Each(t) => {
                self.compile(t)?;
                self.emit(Insn::Each(false));
            }
            Ast::Try(body, handler) => {
                let begin = self.emit(Insn::TryBegin(0));
                self.compile(body)?;
                self.emit(Insn::TryEnd);
                let jump = self.emit(Insn::Jump(0));
                let h = self.here();
                self.patch(begin, h);
                match handler {
                    Some(h) => self.compile(h)?,
                    None => {
                        self.emit(Insn::Backtrack);
                    }
                }
                let end = self.here();
                self.patch(jump, end);
            }
            Ast::Neg(t) => {
                self.compile(t)?;
                let id = builtins::lookup("_negate", 0).ok_or("_negate/0 is not defined")?;
                self.emit(Insn::Native(id, 0));
            }
            Ast::Array(None) => {
                self.emit(Insn::LoadK(Value::arr(Vec::new())));
            }
            Ast::Array(Some(q)) => {
                if let Some(v) = crate::parser::constant(a) {
                    self.emit(Insn::LoadK(v));
                    return Ok(());
                }
                let slot = self.fresh_var();
                self.emit(Insn::Dup);
                self.emit(Insn::LoadK(Value::arr(Vec::new())));
                self.emit(Insn::StoreV(slot));
                let fork = self.emit(Insn::ForkNull(0));
                self.compile(q)?;
                self.emit(Insn::Append(slot));
                self.emit(Insn::Backtrack);
                let end = self.here();
                self.patch(fork, end);
                self.emit(Insn::LoadVN(0, slot));
            }
            Ast::Object(pairs) => {
                if let Some(v) = crate::parser::constant(a) {
                    self.emit(Insn::LoadK(v));
                    return Ok(());
                }
                self.subexp(&Ast::Literal(Value::obj(Map::new())))?;
                for (k, v) in pairs {
                    self.check_key(k)?;
                    self.subexp(k)?;
                    self.subexp(v)?;
                    self.emit(Insn::Insert);
                }
                self.emit(Insn::Pop);
            }
            Ast::Reduce(src, pats, init, body) => {
                let res = self.fresh_var();
                self.emit(Insn::Dup);
                let fork = if one_output(init) {
                    self.compile(init)?;
                    self.emit(Insn::StoreV(res));
                    self.emit(Insn::ForkNull(0))
                } else {
                    // jq's DUPN moves the input out of a slot init's forks share, so later
                    // init outputs reduce over null. A variable gives the same move.
                    let inp = self.fresh_var();
                    self.emit(Insn::StoreV(inp));
                    self.compile(init)?;
                    self.emit(Insn::Dup);
                    self.emit(Insn::StoreV(res));
                    let f = self.emit(Insn::ForkNull(0));
                    self.emit(Insn::LoadVN(0, inp));
                    f
                };
                self.emit(Insn::DupNull);
                self.compile(src)?;
                let mark = self.cur().vars.len();
                self.matchers(pats, &mut |c: &mut Compiler| {
                    c.emit(Insn::LoadVN(0, res));
                    c.compile(body)?;
                    c.emit(Insn::StoreV(res));
                    Ok(())
                })?;
                self.cur().vars.truncate(mark);
                self.emit(Insn::Backtrack);
                let end = self.here();
                self.patch(fork, end);
                self.emit(Insn::LoadVN(0, res));
            }
            Ast::Foreach(src, pats, init, update, extract) => {
                let st = self.fresh_var();
                self.emit(Insn::Dup);
                self.compile(init)?;
                self.emit(Insn::StoreV(st));
                self.emit(Insn::DupNull);
                self.compile(src)?;
                let mark = self.cur().vars.len();
                self.matchers(pats, &mut |c: &mut Compiler| {
                    c.emit(Insn::LoadVN(0, st));
                    c.compile(update)?;
                    c.emit(Insn::Dup);
                    c.emit(Insn::StoreV(st));
                    if let Some(e) = extract {
                        c.compile(e)?;
                    }
                    Ok(())
                })?;
                self.cur().vars.truncate(mark);
            }
            Ast::If(cond, then, els) => {
                self.emit(Insn::Dup);
                self.subexp(cond)?;
                self.emit(Insn::Pop);
                let jf = self.emit(Insn::JumpF(0));
                self.emit(Insn::Pop);
                self.compile(then)?;
                let j = self.emit(Insn::Jump(0));
                let e = self.here();
                self.patch(jf, e);
                self.emit(Insn::Pop);
                if let Some(x) = els {
                    self.compile(x)?;
                }
                let end = self.here();
                self.patch(j, end);
            }
            Ast::Call(name, args, pos) => {
                if let Some(Resolved::Func(..)) | Some(Resolved::Param(..)) = self.resolve(name, args.len()) {
                    return self.call_func(name, args);
                }
                if builtins::lookup(name, args.len()).is_none() && !is_special(name, args.len()) {
                    if *pos > 0 || self.cur_pos.is_none() {
                        self.cur_pos = Some(*pos);
                    }
                    return Err(self.fail(format!("{}/{} is not defined", name, args.len()), name.len()));
                }
                self.special(name, args)?;
            }
            Ast::Var(name) => match self.lookup_var(name) {
                Some((level, slot)) => {
                    self.emit(Insn::LoadV(level, slot));
                }
                None => {
                    if name == "__prog_args" {
                        self.emit(Insn::LoadK(Value::arr(Vec::new())));
                    } else {
                        return Err(self.fail(format!("${} is not defined", name), name.len() + 1));
                    }
                }
            },
            Ast::VarTake(name) => match self.lookup_var(name) {
                Some((level, slot)) => {
                    self.emit(Insn::LoadVN(level, slot));
                }
                None => return Err(self.fail(format!("${} is not defined", name), name.len() + 1)),
            },
            Ast::Loc(pos) => {
                let mut m = Map::new();
                m.insert(Rc::new("file".to_string()), Value::str(&self.file.clone()));
                let line = self.line_of(*pos);
                m.insert(Rc::new("line".to_string()), Value::Num(line as f64));
                self.emit(Insn::LoadK(Value::obj(m)));
            }
            Ast::Pipe(l, r) => {
                self.compile(l)?;
                self.compile(r)?;
            }
            Ast::Comma(l, r) => {
                let fork = self.emit(Insn::Fork(0));
                self.compile(l)?;
                let j = self.emit(Insn::Jump(0));
                let b = self.here();
                self.patch(fork, b);
                self.compile(r)?;
                let end = self.here();
                self.patch(j, end);
            }
            Ast::Bind(src, pats, body) => {
                self.emit(Insn::Dup);
                self.subexp(src)?;
                self.emit(Insn::Pop);
                let mark = self.cur().vars.len();
                self.matchers(pats, &mut |c: &mut Compiler| c.compile(body))?;
                self.cur().vars.truncate(mark);
            }
            Ast::Label(name, body) => {
                let mark = self.cur().vars.len();
                let slot = self.bind_var(&format!("*label-{}", name));
                self.emit(Insn::GenLabel(slot));
                let begin = self.emit(Insn::TryBegin(0));
                self.compile(body)?;
                self.emit(Insn::TryEnd);
                let jump = self.emit(Insn::Jump(0));
                let h = self.here();
                self.patch(begin, h);
                self.emit(Insn::LabelCheck(slot));
                let end = self.here();
                self.patch(jump, end);
                self.cur().vars.truncate(mark);
            }
            Ast::Break(name) => match self.lookup_var(&format!("*label-{}", name)) {
                Some((level, slot)) => {
                    self.emit(Insn::LoadV(level, slot));
                    self.emit(Insn::Raise);
                }
                None => return Err(self.fail(format!("$*label-{} is not defined", name), name.len() + 7)),
            },
            Ast::Defs(defs, body) => {
                let mark = self.cur().defs.len();
                let kept = crate::names::kept(defs, body);
                for (i, d) in defs.iter().enumerate() {
                    if kept[i] {
                        self.funcdef(d)?;
                    }
                }
                self.compile(body)?;
                self.cur().defs.truncate(mark);
            }
            Ast::Binop(op, l, r) => {
                let name = op_name(op);
                // jq folds operators on constants, which --debug-dump-disasm shows.
                match (const_value(l), const_value(r)) {
                    (Some(a), Some(b)) => match builtins::fold_binop(name, &a, &b) {
                        Some(v) => {
                            self.emit(Insn::LoadK(v));
                        }
                        None => self.native(name, &[l, r])?,
                    },
                    _ => self.native(name, &[l, r])?,
                }
            }
            Ast::And(l, r) => {
                self.emit(Insn::Dup);
                self.compile(l)?;
                let jf = self.emit(Insn::JumpF(0));
                self.emit(Insn::Pop);
                self.compile(r)?;
                let jf2 = self.emit(Insn::JumpF(0));
                self.emit(Insn::LoadK(Value::True));
                let j2 = self.emit(Insn::Jump(0));
                let f2 = self.here();
                self.patch(jf2, f2);
                self.emit(Insn::LoadK(Value::False));
                let e2 = self.here();
                self.patch(j2, e2);
                let j = self.emit(Insn::Jump(0));
                let f = self.here();
                self.patch(jf, f);
                self.emit(Insn::Pop);
                self.emit(Insn::LoadK(Value::False));
                let end = self.here();
                self.patch(j, end);
            }
            Ast::Or(l, r) => {
                self.emit(Insn::Dup);
                self.compile(l)?;
                let jf = self.emit(Insn::JumpF(0));
                self.emit(Insn::Pop);
                self.emit(Insn::LoadK(Value::True));
                let j = self.emit(Insn::Jump(0));
                let f = self.here();
                self.patch(jf, f);
                self.emit(Insn::Pop);
                self.compile(r)?;
                let jf2 = self.emit(Insn::JumpF(0));
                self.emit(Insn::LoadK(Value::True));
                let j2 = self.emit(Insn::Jump(0));
                let f2 = self.here();
                self.patch(jf2, f2);
                self.emit(Insn::LoadK(Value::False));
                let end = self.here();
                self.patch(j2, end);
                self.patch(j, end);
            }
            Ast::Alt(l, r) => {
                let found = self.fresh_var();
                self.emit(Insn::Dup);
                self.emit(Insn::LoadK(Value::False));
                self.emit(Insn::StoreV(found));
                let fork = self.emit(Insn::Fork(0));
                self.compile(l)?;
                let jf = self.emit(Insn::JumpF(0));
                self.emit(Insn::Dup);
                self.emit(Insn::LoadK(Value::True));
                self.emit(Insn::StoreV(found));
                let j = self.emit(Insn::Jump(0));
                let notfound = self.here();
                self.patch(jf, notfound);
                self.emit(Insn::Backtrack);
                let tail = self.here();
                self.patch(fork, tail);
                self.emit(Insn::Dup);
                self.emit(Insn::LoadV(0, found));
                let jf2 = self.emit(Insn::JumpF(0));
                self.emit(Insn::Backtrack);
                let pop = self.here();
                self.patch(jf2, pop);
                self.emit(Insn::Pop);
                self.compile(r)?;
                let end = self.here();
                self.patch(j, end);
            }
            Ast::Update(op, lhs, rhs) => {
                let tmp = format!("*tmp{}", self.here());
                let mark = self.cur().vars.len();
                self.emit(Insn::Dup);
                self.compile(rhs)?;
                let slot = self.bind_var(&tmp);
                self.emit(Insn::StoreV(slot));
                let upd = match op {
                    Some(o) => Ast::Binop(*o, Box::new(Ast::Identity), Box::new(Ast::Var(tmp.clone()))),
                    None => Ast::Alt(Box::new(Ast::Identity), Box::new(Ast::Var(tmp.clone()))),
                };
                let call = Ast::Call("_modify".to_string(), vec![(**lhs).clone(), upd], 0);
                self.compile(&call)?;
                self.cur().vars.truncate(mark);
            }
        }
        Ok(())
    }

    /// `.a?`, `.[]?` and `.[i:j]?`: only the final op is optional, as jq's INDEX_OPT.
    fn optional(&mut self, inner: &Ast) -> CResult<()> {
        match inner {
            Ast::Index(t, k) => {
                self.subexp(k)?;
                self.compile(t)?;
                self.emit(Insn::Index(true));
            }
            Ast::Each(t) => {
                self.compile(t)?;
                self.emit(Insn::Each(true));
            }
            Ast::Slice(t, from, to) => {
                self.subexp(from.as_deref().unwrap_or(&Ast::Literal(Value::Null)))?;
                self.subexp(to.as_deref().unwrap_or(&Ast::Literal(Value::Null)))?;
                self.compile(t)?;
                self.emit(Insn::SliceIndex(true));
            }
            other => self.compile(&Ast::Try(Box::new(other.clone()), None))?,
        }
        Ok(())
    }

    fn string(&mut self, fmt: &str, parts: &[StrPart]) -> CResult<()> {
        let mut acc = Ast::Literal(Value::heap_str(""));
        for p in parts {
            let piece = match p {
                StrPart::Text(t) => Ast::Literal(Value::heap_str(t)),
                StrPart::Interp(q) => Ast::Pipe(Box::new(q.clone()), Box::new(Ast::Format(fmt.to_string()))),
            };
            acc = Ast::Binop(Op::Add, Box::new(acc), Box::new(piece));
        }
        self.compile(&acc)
    }

    fn format(&mut self, f: &str) -> CResult<()> {
        let id = builtins::lookup("format", 1).ok_or("format/1 is not defined")?;
        self.emit(Insn::SubexpBegin);
        self.emit(Insn::LoadK(Value::str(f)));
        self.emit(Insn::SubexpEnd);
        self.emit(Insn::Native(id, 1));
        Ok(())
    }

    /// Destructures the value on top of the stack, then compiles `body`.
    fn matchers(&mut self, pats: &[Pattern], body: &mut dyn FnMut(&mut Compiler) -> CResult<()>) -> CResult<()> {
        if pats.len() == 1 {
            self.pattern(&pats[0])?;
            return body(self);
        }
        let mut all = Vec::new();
        for p in pats {
            p.vars(&mut all);
        }
        for v in &all {
            let slot = self.bind_var(v);
            self.emit(Insn::Dup);
            self.emit(Insn::LoadK(Value::Null));
            self.emit(Insn::StoreV(slot));
        }
        let mut jumps = Vec::new();
        let mut i = 0;
        while i < pats.len() {
            let alt = if i + 1 < pats.len() { Some(self.emit(Insn::DestructureAlt(0))) } else { None };
            self.pattern_reuse(&pats[i])?;
            if let Some(a) = alt {
                jumps.push(self.emit(Insn::Jump(0)));
                let next = self.here();
                self.patch(a, next);
            }
            i += 1;
        }
        let b = self.here();
        for j in jumps {
            self.patch(j, b);
        }
        body(self)
    }

    fn pattern(&mut self, p: &Pattern) -> CResult<()> {
        self.pattern_with(p, false, &mut Vec::new())
    }

    fn pattern_reuse(&mut self, p: &Pattern) -> CResult<()> {
        self.pattern_with(p, true, &mut Vec::new())
    }

    // jq binds a repeated name to its first store, so later ones go to a slot nothing reads.
    fn store(&mut self, name: &str, reuse: bool, seen: &mut Vec<String>) {
        if seen.iter().any(|s| s == name) {
            let slot = self.fresh_var();
            self.emit(Insn::StoreV(slot));
            return;
        }
        seen.push(name.to_string());
        let slot = if reuse {
            match self.lookup_var(name) {
                Some((0, s)) => s,
                _ => self.bind_var(name),
            }
        } else {
            self.bind_var(name)
        };
        self.emit(if reuse { Insn::StoreVN(slot) } else { Insn::StoreV(slot) });
    }

    fn pattern_with(&mut self, p: &Pattern, reuse: bool, seen: &mut Vec<String>) -> CResult<()> {
        match p {
            Pattern::Var(n) => {
                self.store(n, reuse, seen);
            }
            Pattern::Array(items) => {
                // Like jq's gen_array_matcher, the last element is matched first.
                let mut i = items.len();
                while i > 0 {
                    i -= 1;
                    self.emit(Insn::Dup);
                    self.subexp(&Ast::Literal(Value::Num(i as f64)))?;
                    self.emit(Insn::Index(false));
                    self.pattern_with(&items[i], reuse, seen)?;
                }
                self.emit(Insn::Pop);
            }
            Pattern::Object(entries) => {
                for (key, name, sub) in entries {
                    self.check_key(key)?;
                    self.emit(Insn::Dup);
                    self.subexp(key)?;
                    self.emit(Insn::Index(false));
                    if let Some(n) = name {
                        if sub.is_some() {
                            self.emit(Insn::Dup);
                        }
                        self.store(n, reuse, seen);
                    }
                    if let Some(sp) = sub {
                        self.pattern_with(sp, reuse, seen)?;
                    }
                }
                self.emit(Insn::Pop);
            }
        }
        Ok(())
    }
}

enum Resolved {
    Func(usize, usize),
    Param(usize, usize),
}

/// Frame slots a fast `|=` uses; see `Vm::mod_put`.
pub const MOD_SLOTS: usize = 8;

fn strip(a: &Ast) -> &Ast {
    match a {
        Ast::Pos(_, inner) | Ast::Located(_, _, inner) => strip(inner),
        other => other,
    }
}

/// The keys of `.a.b[0]`-style paths: string or whole-number literal keys only.
fn const_path(a: &Ast) -> Option<Value> {
    let mut keys = Vec::new();
    let mut cur = strip(a);
    loop {
        match cur {
            Ast::Identity => break,
            Ast::Index(t, k) => {
                match strip(k) {
                    Ast::Literal(v @ (Value::Str(_) | Value::Tiny(..))) => keys.push(v.clone()),
                    Ast::Literal(Value::Num(x) | Value::Short(_, _, x)) if x.fract() == 0.0 && x.abs() < 1e9 => keys.push(Value::Num(*x)),
                    _ => return None,
                }
                cur = strip(t);
            }
            _ => return None,
        }
    }
    if keys.is_empty() {
        return None;
    }
    keys.reverse();
    Some(Value::arr(keys))
}

/// Expressions with at most one output, so nothing can backtrack into them.
fn one_output(a: &Ast) -> bool {
    matches!(strip(a), Ast::Identity | Ast::Literal(_) | Ast::Var(_))
        || crate::parser::constant(a).is_some()
        || const_path(a).is_some()
}

fn is_special(name: &str, arity: usize) -> bool {
    matches!((name, arity), ("empty", 0) | ("path", 1) | ("range", 2) | ("builtins", 0) | ("_recurse", 0) | ("_paths", 0))
}


/// A listing of the main program and the user functions it reaches, for `--debug-dump-disasm`.
pub fn disasm(p: &Program) -> String {
    let mut seen = vec![false; p.funcs.len()];
    let mut todo = vec![p.main];
    seen[p.main] = true;
    while let Some(f) = todo.pop() {
        for insn in p.funcs[f].code.iter() {
            if let Insn::Call(g, _, args) = insn {
                let mut next = vec![*g];
                for a in args.iter() {
                    if let Arg::Lambda(l) = a {
                        next.push(*l);
                    }
                }
                for g in next {
                    if g < seen.len() && !seen[g] && (g >= p.user_from || f >= p.user_from) {
                        seen[g] = true;
                        todo.push(g);
                    }
                }
            }
        }
    }
    let mut out = String::new();
    for (i, insn) in p.funcs[p.main].code.iter().enumerate() {
        out.push_str(&format!("{:04} {:?}\n", i, insn));
    }
    for (f, func) in p.funcs.iter().enumerate() {
        if f == p.main || !seen[f] || f < p.user_from {
            continue;
        }
        let name = if func.name == "lambda" { "@lambda" } else { func.name.as_str() };
        out.push_str(&format!("{}:{}:\n", name, f));
        for (i, insn) in func.code.iter().enumerate() {
            out.push_str(&format!("  {:04} {:?}\n", i, insn));
        }
    }
    out
}

pub fn op_name(op: &Op) -> &'static str {
    match op {
        Op::Add => "_plus",
        Op::Sub => "_minus",
        Op::Mul => "_multiply",
        Op::Div => "_divide",
        Op::Mod => "_mod",
        Op::Eq => "_equal",
        Op::Ne => "_notequal",
        Op::Lt => "_less",
        Op::Le => "_lesseq",
        Op::Gt => "_greater",
        Op::Ge => "_greatereq",
    }
}

fn is_const_str(a: &Ast) -> bool {
    match a {
        Ast::Pos(_, inner) => is_const_str(inner),
        Ast::Literal(Value::Str(_) | Value::Tiny(..)) => true,
        _ => false,
    }
}

/// The value of a constant expression: a literal, or an operator on constants.
fn const_value(a: &Ast) -> Option<Value> {
    match a {
        Ast::Literal(v) => Some(v.clone()),
        Ast::Binop(op, l, r) => builtins::fold_binop(op_name(op), &const_value(l)?, &const_value(r)?),
        _ => None,
    }
}
