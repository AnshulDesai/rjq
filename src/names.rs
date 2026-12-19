//! Finds undefined functions and variables in jq's order: a function's own code first (with C builtins'
//! arguments in place), then its subfunctions only if that code had none. Unused definitions are dropped.

use crate::ast::*;
use crate::compile::Compiler;

/// An undefined name: the message and where jq places it.
pub struct NameError {
    pub msg: String,
    pub pos: Option<usize>,
    pub len: usize,
}

#[derive(Clone, Default)]
struct Scope {
    defs: Vec<(String, usize)>,
    params: Vec<String>,
    vars: Vec<String>,
}

enum Sub {
    Lambda(Ast),
    Def(FuncDef),
}

struct Check<'a> {
    c: &'a Compiler,
    scopes: Vec<Scope>,
    pos: Option<usize>,
    span: Option<usize>,
    errors: Vec<NameError>,
}

fn is_cfunc(name: &str, arity: usize) -> bool {
    let mut i = 0;
    while i < crate::syntax::CFUNCS.len() {
        let (n, a) = crate::syntax::CFUNCS[i];
        if n == name && a == arity {
            return true;
        }
        i += 1;
    }
    false
}

/// Checks the main program (`defs` then `body`) against the builtins and globals already in `c`.
pub fn check(c: &Compiler, defs: &[FuncDef], body: &Ast) -> Vec<NameError> {
    let mut k = Check { c, scopes: vec![Scope::default()], pos: None, span: None, errors: Vec::new() };
    let top = Ast::Defs(defs.to_vec(), Box::new(body.clone()));
    let scopes = k.scopes.clone();
    k.function(&top, scopes);
    k.errors
}

impl<'a> Check<'a> {
    fn fail(&mut self, msg: String, len: usize) {
        self.errors.push(NameError { msg, pos: self.pos, len });
    }

    // jq's compile(): this function's code, then its subfunctions if that code had no errors.
    fn function(&mut self, body: &Ast, scopes: Vec<Scope>) -> usize {
        let saved = std::mem::replace(&mut self.scopes, scopes);
        let saved_pos = self.pos;
        let before = self.errors.len();
        let mut subs = Vec::new();
        self.walk(body, &mut subs);
        let mut n = self.errors.len() - before;
        if n == 0 {
            for (sub, scopes) in subs {
                n += match sub {
                    Sub::Lambda(a) => self.function(&a, scopes),
                    Sub::Def(d) => {
                        let mut sc = scopes;
                        let mut s = Scope::default();
                        for p in &d.params {
                            match p {
                                Param::Filter(name) => s.params.push(name.clone()),
                                Param::Value(name) => {
                                    s.params.push(name.clone());
                                    s.vars.push(name.clone());
                                }
                            }
                        }
                        sc.push(s);
                        self.function(&d.body, sc)
                    }
                };
            }
        }
        self.scopes = saved;
        self.pos = saved_pos;
        n
    }

    fn local(&self, name: &str, arity: usize) -> Option<bool> {
        let mut i = self.scopes.len();
        while i > 0 {
            i -= 1;
            let s = &self.scopes[i];
            if s.defs.iter().rev().any(|(n, a)| n == name && *a == arity) {
                return Some(false);
            }
            if arity == 0 && s.params.iter().any(|p| p == name) {
                return Some(true);
            }
        }
        None
    }

    fn has_var(&self, name: &str) -> bool {
        self.scopes.iter().any(|s| s.vars.iter().any(|v| v == name)) || self.c.has_global_var(name) || name == "__prog_args"
    }

    fn defer(&self, a: &Ast, subs: &mut Vec<(Sub, Vec<Scope>)>) {
        if let Ast::Call(name, args, _) = strip(a) {
            if args.is_empty() && self.local(name, 0) == Some(true) {
                return;
            }
        }
        subs.push((Sub::Lambda(a.clone()), self.scopes.clone()));
    }

    fn with_vars(&mut self, names: Vec<String>, a: &Ast, subs: &mut Vec<(Sub, Vec<Scope>)>) {
        self.scopes.push(Scope { defs: Vec::new(), params: Vec::new(), vars: names });
        self.walk(a, subs);
        self.scopes.pop();
    }

    fn patterns(&mut self, pats: &[Pattern], subs: &mut Vec<(Sub, Vec<Scope>)>) -> Vec<String> {
        let mut vars = Vec::new();
        for p in pats {
            self.pattern(p, subs);
            p.vars(&mut vars);
        }
        vars
    }

    fn pattern(&mut self, p: &Pattern, subs: &mut Vec<(Sub, Vec<Scope>)>) {
        match p {
            Pattern::Var(_) => {}
            Pattern::Array(items) => {
                for q in items.iter().rev() {
                    self.pattern(q, subs);
                }
            }
            Pattern::Object(entries) => {
                for (k, _, sub) in entries {
                    self.walk(k, subs);
                    if let Some(q) = sub {
                        self.pattern(q, subs);
                    }
                }
            }
        }
    }

    // jq's expand_call_arglist, in the order jq lays out each construct's code.
    fn walk(&mut self, a: &Ast, subs: &mut Vec<(Sub, Vec<Scope>)>) {
        match a {
            Ast::Pos(p, inner) => {
                let old = self.pos;
                self.pos = Some(*p);
                self.walk(inner, subs);
                self.pos = old;
            }
            Ast::Located(p, len, inner) => {
                let (old, old_span) = (self.pos, self.span);
                self.pos = Some(*p);
                self.span = Some(*len);
                self.walk(inner, subs);
                self.pos = old;
                self.span = old_span;
            }
            Ast::Identity | Ast::Literal(_) | Ast::Format(_) | Ast::Loc(_) | Ast::VarTake(_) => {}
            Ast::Recurse => {}
            Ast::Str(_, parts) => {
                for p in parts {
                    if let StrPart::Interp(x) = p {
                        self.walk(x, subs);
                    }
                }
            }
            Ast::Index(t, k) => {
                self.walk(k, subs);
                self.walk(t, subs);
            }
            Ast::Slice(t, from, to) => {
                if let Some(x) = from {
                    self.walk(x, subs);
                }
                if let Some(x) = to {
                    self.walk(x, subs);
                }
                self.walk(t, subs);
            }
            Ast::Each(t) | Ast::Opt(t) | Ast::Neg(t) => self.walk(t, subs),
            Ast::Try(b, h) => {
                self.walk(b, subs);
                if let Some(x) = h {
                    self.walk(x, subs);
                }
            }
            Ast::Array(q) => {
                if let Some(x) = q {
                    self.walk(x, subs);
                }
            }
            Ast::Object(pairs) => {
                for (k, v) in pairs {
                    self.walk(k, subs);
                    self.walk(v, subs);
                }
            }
            Ast::Reduce(src, pats, init, body) => {
                self.walk(init, subs);
                self.walk(src, subs);
                let vars = self.patterns(pats, subs);
                self.with_vars(vars, body, subs);
            }
            Ast::Foreach(src, pats, init, update, extract) => {
                self.walk(init, subs);
                self.walk(src, subs);
                let vars = self.patterns(pats, subs);
                self.scopes.push(Scope { defs: Vec::new(), params: Vec::new(), vars });
                self.walk(update, subs);
                if let Some(x) = extract {
                    self.walk(x, subs);
                }
                self.scopes.pop();
            }
            Ast::If(c, t, e) => {
                self.walk(c, subs);
                self.walk(t, subs);
                if let Some(x) = e {
                    self.walk(x, subs);
                }
            }
            Ast::Call(name, args, pos) => {
                let inline = match self.local(name, args.len()) {
                    Some(_) => false,
                    None if self.c.has_global_fn(name, args.len()) => is_cfunc(name, args.len()),
                    None => {
                        let old = self.pos;
                        if *pos > 0 || self.pos.is_none() {
                            self.pos = Some(*pos);
                        }
                        self.fail(format!("{}/{} is not defined", name, args.len()), name.len());
                        self.pos = old;
                        return;
                    }
                };
                for x in args {
                    if inline {
                        self.walk(x, subs);
                    } else {
                        self.defer(x, subs);
                    }
                }
            }
            Ast::Var(name) => {
                if !self.has_var(name) {
                    let len = self.span.unwrap_or(name.len() + 1);
                    self.fail(format!("${} is not defined", name), len);
                }
            }
            Ast::Pipe(l, r) | Ast::Comma(l, r) | Ast::Binop(_, l, r) | Ast::And(l, r) | Ast::Or(l, r) | Ast::Alt(l, r) => {
                self.walk(l, subs);
                self.walk(r, subs);
            }
            Ast::Bind(src, pats, body) => {
                self.walk(src, subs);
                let vars = self.patterns(pats, subs);
                self.with_vars(vars, body, subs);
            }
            Ast::Label(name, body) => self.with_vars(vec![format!("*label-{}", name)], body, subs),
            Ast::Break(name) => {
                if !self.has_var(&format!("*label-{}", name)) {
                    let len = self.span.unwrap_or(name.len() + 7);
                    self.fail(format!("$*label-{} is not defined", name), len);
                }
            }
            Ast::Update(_, lhs, rhs) => {
                self.walk(rhs, subs);
                self.defer(lhs, subs);
            }
            Ast::Defs(defs, body) => {
                let kept = kept(defs, body);
                self.scopes.push(Scope::default());
                for (i, d) in defs.iter().enumerate() {
                    if !kept[i] {
                        continue;
                    }
                    let last = self.scopes.len() - 1;
                    self.scopes[last].defs.push((d.name.clone(), d.params.len()));
                    subs.push((Sub::Def(d.clone()), self.scopes.clone()));
                }
                self.walk(body, subs);
                self.scopes.pop();
            }
        }
    }
}

fn strip(a: &Ast) -> &Ast {
    match a {
        Ast::Pos(_, inner) | Ast::Located(_, _, inner) => strip(inner),
        other => other,
    }
}

// block_bind_referenced, innermost first: a definition stays only if what follows it refers to it.
pub fn kept(defs: &[FuncDef], body: &Ast) -> Vec<bool> {
    let mut keep = vec![false; defs.len()];
    let mut i = defs.len();
    while i > 0 {
        i -= 1;
        let (name, arity) = (&defs[i].name, defs[i].params.len());
        // A later definition of the same name takes every reference after it, its own body included.
        let mut end = defs.len();
        for j in i + 1..defs.len() {
            if defs[j].name == *name && defs[j].params.len() == arity {
                end = j;
                break;
            }
        }
        let mut used = end == defs.len() && refers(body, name, arity);
        for j in i + 1..end {
            used = used || (keep[j] && def_refers(&defs[j], name, arity));
        }
        keep[i] = used;
    }
    keep
}

fn def_refers(d: &FuncDef, name: &str, arity: usize) -> bool {
    if d.name == name && d.params.len() == arity {
        return false;
    }
    if arity == 0 {
        for p in &d.params {
            if let Param::Filter(n) | Param::Value(n) = p {
                if n == name {
                    return false;
                }
            }
        }
    }
    refers(&d.body, name, arity)
}

// Whether `a` calls `name/arity` without an inner definition or parameter shadowing it.
fn refers(a: &Ast, name: &str, arity: usize) -> bool {
    match a {
        Ast::Call(n, args, _) => (n == name && args.len() == arity) || args.iter().any(|x| refers(x, name, arity)),
        Ast::Recurse => name == "recurse" && arity == 0,
        Ast::Defs(defs, body) => {
            let kept = kept(defs, body);
            for (i, d) in defs.iter().enumerate() {
                if d.name == name && d.params.len() == arity {
                    return defs[..i].iter().enumerate().any(|(j, e)| kept[j] && def_refers(e, name, arity));
                }
            }
            refers(body, name, arity) || defs.iter().enumerate().any(|(j, e)| kept[j] && def_refers(e, name, arity))
        }
        _ => {
            let mut found = false;
            children(a, &mut |x| found = found || refers(x, name, arity));
            found
        }
    }
}

/// Whether `a` reads the variable `$name` anywhere, shadowed or not.
pub fn reads_var(a: &Ast, name: &str) -> bool {
    let mut todo = vec![a];
    while let Some(x) = todo.pop() {
        match x {
            Ast::Var(n) | Ast::VarTake(n) if n == name => return true,
            Ast::Call(_, args, _) => {
                for arg in args {
                    todo.push(arg);
                }
            }
            Ast::Defs(defs, body) => {
                for d in defs {
                    todo.push(&d.body);
                }
                todo.push(body);
            }
            _ => children(x, &mut |c| todo.push(c)),
        }
    }
    false
}

/// Every `name/arity` that `a` may call, nested definitions included, shadowed or not.
pub fn calls(a: &Ast, out: &mut Vec<(String, usize)>) {
    let mut todo = vec![a];
    while let Some(x) = todo.pop() {
        match x {
            Ast::Call(n, args, _) => {
                out.push((n.clone(), args.len()));
                for arg in args {
                    todo.push(arg);
                }
            }
            Ast::Recurse => out.push(("recurse".to_string(), 0)),
            Ast::Update(_, l, r) => {
                out.push(("_modify".to_string(), 2));
                todo.push(l);
                todo.push(r);
            }
            Ast::Defs(defs, body) => {
                for d in defs {
                    todo.push(&d.body);
                }
                todo.push(body);
            }
            _ => children(x, &mut |c| todo.push(c)),
        }
    }
}

fn children<'a>(a: &'a Ast, f: &mut dyn FnMut(&'a Ast)) {
    match a {
        Ast::Pos(_, x) | Ast::Located(_, _, x) | Ast::Each(x) | Ast::Opt(x) | Ast::Neg(x) => f(x),
        Ast::Str(_, parts) => {
            for p in parts {
                if let StrPart::Interp(x) = p {
                    f(x);
                }
            }
        }
        Ast::Index(t, k) => {
            f(t);
            f(k);
        }
        Ast::Slice(t, a, b) => {
            f(t);
            if let Some(x) = a {
                f(x);
            }
            if let Some(x) = b {
                f(x);
            }
        }
        Ast::Try(b, h) => {
            f(b);
            if let Some(x) = h {
                f(x);
            }
        }
        Ast::Array(q) => {
            if let Some(x) = q {
                f(x);
            }
        }
        Ast::Object(pairs) => {
            for (k, v) in pairs {
                f(k);
                f(v);
            }
        }
        Ast::Reduce(s, pats, i, b) => {
            f(s);
            pattern_exprs(pats, f);
            f(i);
            f(b);
        }
        Ast::Foreach(s, pats, i, u, e) => {
            f(s);
            pattern_exprs(pats, f);
            f(i);
            f(u);
            if let Some(x) = e {
                f(x);
            }
        }
        Ast::If(c, t, e) => {
            f(c);
            f(t);
            if let Some(x) = e {
                f(x);
            }
        }
        Ast::Pipe(l, r) | Ast::Comma(l, r) | Ast::Binop(_, l, r) | Ast::And(l, r) | Ast::Or(l, r) | Ast::Alt(l, r) | Ast::Update(_, l, r) => {
            f(l);
            f(r);
        }
        Ast::Bind(s, pats, b) => {
            f(s);
            pattern_exprs(pats, f);
            f(b);
        }
        Ast::Label(_, b) => f(b),
        _ => {}
    }
}

fn pattern_exprs<'a>(pats: &'a [Pattern], f: &mut dyn FnMut(&'a Ast)) {
    for p in pats {
        match p {
            Pattern::Var(_) => {}
            Pattern::Array(items) => pattern_exprs(items, f),
            Pattern::Object(entries) => {
                for (k, _, sub) in entries {
                    f(k);
                    if let Some(q) = sub {
                        pattern_exprs(std::slice::from_ref(q), f);
                    }
                }
            }
        }
    }
}
