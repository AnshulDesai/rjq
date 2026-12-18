//! The backtracking interpreter, after jq's execute.c. All state is persistent or
//! heap-allocated, so no jq program can overflow the native stack.

use crate::builtins::{self, Ctx, Raise};
use crate::compile::{Arg, Insn, Program};
use crate::json;
use crate::ops;
use crate::value::{equal, Map, Value};
use std::cell::RefCell;
use std::rc::Rc;

struct SNode {
    v: Value,
    next: Stack,
}
type Stack = Option<Rc<SNode>>;

pub struct Frame {
    parent: Option<Rc<Frame>>,
    vars: RefCell<Vec<Value>>,
    args: Vec<Closure>,
}

#[derive(Clone)]
struct Closure {
    func: usize,
    env: Rc<Frame>,
}

struct CNode {
    func: usize,
    pc: usize,
    frame: Rc<Frame>,
    next: Calls,
}
type Calls = Option<Rc<CNode>>;

struct PNode {
    key: Value,
    parent: PathList,
}
type PathList = Option<Rc<PNode>>;

/// The path being tracked inside `path(f)`, and the value it should lead to.
#[derive(Clone)]
struct Track {
    path: PathList,
    at: Value,
}

struct PSave {
    track: Option<Track>,
    subexp: u32,
    next: Option<Rc<PSave>>,
}

#[derive(Clone)]
struct State {
    func: usize,
    pc: usize,
    stack: Stack,
    frame: Rc<Frame>,
    calls: Calls,
    track: Option<Track>,
    subexp: u32,
    saved: Option<Rc<PSave>>,
}

enum Kind {
    Fork,
    Try,
    TryExit,
    Alt,
    Each(Value, usize),
    Range(f64, f64),
    NullVar(Rc<Frame>, usize),
}

struct Cp {
    kind: Kind,
    st: State,
}

pub enum Step {
    Out(Value),
    Err(Value),
    Halt(i32, Option<Value>),
}

pub struct Vm {
    prog: Rc<Program>,
    st: State,
    cps: Vec<Cp>,
    done: bool,
    resume: bool,
    labels: f64,
    pub halted: bool,
    pub ctx: Ctx,
}

fn push(s: &mut Stack, v: Value) {
    let next = s.take();
    *s = Some(Rc::new(SNode { v, next }));
}

fn pop(s: &mut Stack) -> Value {
    match s.take() {
        Some(node) => match Rc::try_unwrap(node) {
            Ok(n) => {
                *s = n.next;
                n.v
            }
            Err(rc) => {
                *s = rc.next.clone();
                rc.v.clone()
            }
        },
        None => Value::Null,
    }
}

fn top(s: &Stack) -> Value {
    match s {
        Some(n) => n.v.clone(),
        None => Value::Null,
    }
}

fn is_falsy(s: &Stack) -> bool {
    match s {
        Some(n) => !n.v.is_truthy(),
        None => true,
    }
}

/// jq's jv_identical: same container, same bits, or same constant.
fn identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) | (Value::True, Value::True) | (Value::False, Value::False) => true,
        (Value::Num(x), Value::Num(y)) => x.to_bits() == y.to_bits(),
        (Value::Lit(x), Value::Lit(y)) => Rc::ptr_eq(x, y),
        (Value::Str(x), Value::Str(y)) => Rc::ptr_eq(x, y),
        (Value::Arr(x), Value::Arr(y)) => Rc::ptr_eq(x, y),
        (Value::Obj(x), Value::Obj(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

fn path_to_value(p: &PathList) -> Value {
    let mut keys = Vec::new();
    let mut cur = p.clone();
    while let Some(n) = cur {
        keys.push(n.key.clone());
        cur = n.parent.clone();
    }
    keys.reverse();
    Value::arr(keys)
}

fn frame_at(f: &Rc<Frame>, level: usize) -> Rc<Frame> {
    let mut cur = f.clone();
    let mut i = 0;
    while i < level {
        cur = match &cur.parent {
            Some(p) => p.clone(),
            None => cur.clone(),
        };
        i += 1;
    }
    cur
}

impl Vm {
    pub fn new(prog: Rc<Program>, globals: Vec<Value>, ctx: Ctx) -> Vm {
        let main = prog.main;
        let n = prog.funcs[main].nlocals;
        let mut vars = vec![Value::Null; n];
        let mut i = 0;
        while i < globals.len() && i < n {
            vars[i] = globals[i].clone();
            i += 1;
        }
        let frame = Rc::new(Frame { parent: None, vars: RefCell::new(vars), args: Vec::new() });
        let st = State { func: main, pc: 0, stack: None, frame, calls: None, track: None, subexp: 0, saved: None };
        Vm { prog, st, cps: Vec::new(), done: true, resume: false, labels: 0.0, halted: false, ctx }
    }

    /// Starts the program on a new input.
    pub fn start(&mut self, input: Value) {
        self.cps.clear();
        let mut root = self.st.frame.clone();
        while let Some(p) = root.parent.clone() {
            root = p;
        }
        self.st = State { func: self.prog.main, pc: 0, stack: None, frame: root, calls: None, track: None, subexp: 0, saved: None };
        push(&mut self.st.stack, input);
        self.done = false;
        self.resume = false;
    }

    fn tracking(&self) -> bool {
        self.st.subexp == 0 && self.st.track.is_some()
    }

    fn intact(&self, v: &Value) -> bool {
        match &self.st.track {
            Some(t) if self.st.subexp == 0 => identical(v, &t.at),
            _ => true,
        }
    }

    fn path_append(&mut self, key: Value, v: &Value) {
        if self.st.subexp != 0 {
            return;
        }
        if let Some(t) = &self.st.track {
            let node = Rc::new(PNode { key, parent: t.path.clone() });
            self.st.track = Some(Track { path: Some(node), at: v.clone() });
        }
    }

    fn save(&mut self, kind: Kind, pc: usize) {
        let mut st = self.st.clone();
        st.pc = pc;
        self.cps.push(Cp { kind, st });
    }

    /// Runs to the next output, error or end. `None` means no more outputs.
    pub fn next(&mut self) -> Option<Step> {
        if self.done {
            return None;
        }
        let mut raising: Option<Value> = None;
        let mut backtracking = self.resume;
        self.resume = false;
        loop {
            if let Some(e) = raising.take() {
                match self.unwind(e) {
                    Ok(()) => {}
                    Err(e) => {
                        self.done = true;
                        return Some(Step::Err(e));
                    }
                }
                continue;
            }
            if backtracking {
                backtracking = false;
                match self.backtrack() {
                    Ok(true) => {}
                    Ok(false) => {
                        self.done = true;
                        return None;
                    }
                    Err(e) => raising = Some(e),
                }
                continue;
            }
            let prog = self.prog.clone();
            let insn = &prog.funcs[self.st.func].code[self.st.pc];
            self.st.pc += 1;
            match insn {
                Insn::Dup => {
                    let v = top(&self.st.stack);
                    push(&mut self.st.stack, v);
                }
                Insn::Pop => {
                    pop(&mut self.st.stack);
                }
                Insn::LoadK(v) => {
                    pop(&mut self.st.stack);
                    push(&mut self.st.stack, v.clone());
                }
                Insn::SubexpBegin => {
                    let v = top(&self.st.stack);
                    push(&mut self.st.stack, v);
                    self.st.subexp += 1;
                }
                Insn::SubexpEnd => {
                    let a = pop(&mut self.st.stack);
                    let b = pop(&mut self.st.stack);
                    push(&mut self.st.stack, a);
                    push(&mut self.st.stack, b);
                    self.st.subexp = self.st.subexp.saturating_sub(1);
                }
                Insn::Index(opt) => {
                    let t = pop(&mut self.st.stack);
                    let k = pop(&mut self.st.stack);
                    if !self.intact(&t) {
                        raising = Some(Value::string(format!(
                            "Invalid path expression near attempt to access element {} of {}",
                            json::to_json_trunc(&k, 15),
                            json::to_json_trunc(&t, 30)
                        )));
                        continue;
                    }
                    match ops::get(&t, &k) {
                        Ok(v) => {
                            self.path_append(k, &v);
                            push(&mut self.st.stack, v);
                        }
                        Err(e) => {
                            if *opt {
                                backtracking = true;
                            } else {
                                raising = Some(e);
                            }
                        }
                    }
                }
                Insn::SliceIndex(opt) => {
                    let t = pop(&mut self.st.stack);
                    let to = pop(&mut self.st.stack);
                    let from = pop(&mut self.st.stack);
                    let mut m = Map::new();
                    m.insert(Rc::new("start".to_string()), from);
                    m.insert(Rc::new("end".to_string()), to);
                    let k = Value::obj(m);
                    if !self.intact(&t) {
                        raising = Some(Value::string(format!(
                            "Invalid path expression near attempt to access element {} of {}",
                            json::to_json_trunc(&k, 15),
                            json::to_json_trunc(&t, 30)
                        )));
                        continue;
                    }
                    let r = match (&t, &k) {
                        (Value::Null, _) | (Value::Arr(_), _) | (Value::Str(_), _) => ops::get(&t, &k),
                        _ => Err(ops::err(format!("Cannot index {} with object", t.type_name()))),
                    };
                    match r {
                        Ok(v) => {
                            self.path_append(k, &v);
                            push(&mut self.st.stack, v);
                        }
                        Err(e) => {
                            if *opt {
                                backtracking = true;
                            } else {
                                raising = Some(e);
                            }
                        }
                    }
                }
                Insn::Each(opt) => {
                    let c = pop(&mut self.st.stack);
                    if !self.intact(&c) {
                        raising = Some(Value::string(format!(
                            "Invalid path expression near attempt to iterate through {}",
                            json::to_json_trunc(&c, 30)
                        )));
                        continue;
                    }
                    match &c {
                        Value::Arr(_) | Value::Obj(_) => {
                            let pc = self.st.pc;
                            if !self.each_step(c, 0, pc) {
                                backtracking = true;
                            }
                        }
                        _ => {
                            if *opt {
                                backtracking = true;
                            } else {
                                raising = Some(Value::string(format!(
                                    "Cannot iterate over {} ({})",
                                    c.type_name(),
                                    json::to_json_trunc(&c, 15)
                                )));
                            }
                        }
                    }
                }
                Insn::Fork(t) => {
                    self.save(Kind::Fork, *t);
                }
                Insn::Backtrack => backtracking = true,
                Insn::Jump(t) => self.st.pc = *t,
                Insn::JumpF(t) => {
                    if is_falsy(&self.st.stack) {
                        self.st.pc = *t;
                    }
                }
                Insn::StoreV(slot) => {
                    let v = pop(&mut self.st.stack);
                    self.st.frame.vars.borrow_mut()[*slot] = v;
                }
                Insn::StoreVN(slot) => {
                    let v = pop(&mut self.st.stack);
                    self.st.frame.vars.borrow_mut()[*slot] = v;
                    let f = self.st.frame.clone();
                    let pc = self.st.pc;
                    self.save(Kind::NullVar(f, *slot), pc);
                }
                Insn::LoadV(level, slot) => {
                    pop(&mut self.st.stack);
                    let f = frame_at(&self.st.frame, *level);
                    let v = f.vars.borrow()[*slot].clone();
                    push(&mut self.st.stack, v);
                }
                Insn::LoadVN(level, slot) => {
                    pop(&mut self.st.stack);
                    let f = frame_at(&self.st.frame, *level);
                    let v = std::mem::replace(&mut f.vars.borrow_mut()[*slot], Value::Null);
                    push(&mut self.st.stack, v);
                }
                Insn::Append(slot) => {
                    let v = pop(&mut self.st.stack);
                    let mut vars = self.st.frame.vars.borrow_mut();
                    let cur = std::mem::replace(&mut vars[*slot], Value::Null);
                    vars[*slot] = match cur {
                        Value::Arr(mut a) => {
                            Rc::make_mut(&mut a).push(v);
                            Value::Arr(a)
                        }
                        _ => Value::arr(vec![v]),
                    };
                }
                Insn::Insert => {
                    let stktop = pop(&mut self.st.stack);
                    let v = pop(&mut self.st.stack);
                    let k = pop(&mut self.st.stack);
                    let obj = pop(&mut self.st.stack);
                    match (obj, k) {
                        (Value::Obj(mut m), Value::Str(k)) => {
                            Rc::make_mut(&mut m).insert(k, v);
                            push(&mut self.st.stack, Value::Obj(m));
                            push(&mut self.st.stack, stktop);
                        }
                        (_, k) => {
                            raising = Some(Value::string(format!(
                                "Cannot use {} ({}) as object key",
                                k.type_name(),
                                json::to_json_trunc(&k, 15)
                            )));
                        }
                    }
                }
                Insn::Range => {
                    let _input = pop(&mut self.st.stack);
                    let upto = pop(&mut self.st.stack);
                    let from = pop(&mut self.st.stack);
                    match (from.as_f64(), upto.as_f64()) {
                        (Some(a), Some(b)) => {
                            if a < b {
                                let pc = self.st.pc;
                                self.save(Kind::Range(a + 1.0, b), pc);
                                push(&mut self.st.stack, Value::Num(a));
                            } else {
                                backtracking = true;
                            }
                        }
                        _ => raising = Some(Value::str("Range bounds must be numeric")),
                    }
                }
                Insn::Native(id, nargs) => {
                    let input = pop(&mut self.st.stack);
                    let mut args = Vec::with_capacity(*nargs);
                    let mut i = 0;
                    while i < *nargs {
                        args.push(pop(&mut self.st.stack));
                        i += 1;
                    }
                    if *id == builtins::TRACKING {
                        push(&mut self.st.stack, Value::from_bool(self.st.track.is_some()));
                        continue;
                    }
                    if *id == builtins::GETPATH {
                        match self.getpath(input, &args[0]) {
                            Ok(v) => push(&mut self.st.stack, v),
                            Err(e) => raising = Some(e),
                        }
                        continue;
                    }
                    match builtins::call(*id, &mut self.ctx, input, args) {
                        Ok(v) => push(&mut self.st.stack, v),
                        Err(Raise::Error(e)) => raising = Some(e),
                        Err(Raise::Empty) => backtracking = true,
                        Err(Raise::Halt(code, v)) => {
                            self.done = true;
                            return Some(Step::Halt(code, v));
                        }
                    }
                }
                Insn::Call(func, level, args) => {
                    let env = frame_at(&self.st.frame, *level);
                    let mut closures = Vec::with_capacity(args.len());
                    for a in args.iter() {
                        closures.push(match a {
                            Arg::Lambda(f) => Closure { func: *f, env: self.st.frame.clone() },
                            Arg::Param(l, i) => frame_at(&self.st.frame, *l).args[*i].clone(),
                        });
                    }
                    self.enter(*func, env, closures);
                }
                Insn::CallParam(level, idx) => {
                    let c = frame_at(&self.st.frame, *level).args[*idx].clone();
                    self.enter(c.func, c.env, Vec::new());
                }
                Insn::Ret => match self.st.calls.take() {
                    Some(node) => {
                        self.st.func = node.func;
                        self.st.pc = node.pc;
                        self.st.frame = node.frame.clone();
                        self.st.calls = node.next.clone();
                    }
                    None => {
                        self.done = true;
                        return None;
                    }
                },
                Insn::TryBegin(h) => self.save(Kind::Try, *h),
                Insn::TryEnd => {
                    let pc = self.st.pc;
                    self.save(Kind::TryExit, pc);
                }
                Insn::DestructureAlt(next) => self.save(Kind::Alt, *next),
                Insn::PathBegin => {
                    let v = top(&self.st.stack);
                    let saved = PSave { track: self.st.track.take(), subexp: self.st.subexp, next: self.st.saved.take() };
                    self.st.saved = Some(Rc::new(saved));
                    self.st.track = Some(Track { path: None, at: v });
                    self.st.subexp = 0;
                }
                Insn::PathEnd => {
                    let v = pop(&mut self.st.stack);
                    if !self.intact(&v) {
                        raising = Some(Value::string(format!("Invalid path expression with result {}", json::to_json_trunc(&v, 30))));
                        continue;
                    }
                    let path = match &self.st.track {
                        Some(t) => path_to_value(&t.path),
                        None => Value::arr(Vec::new()),
                    };
                    match self.st.saved.take() {
                        Some(s) => {
                            self.st.track = s.track.clone();
                            self.st.subexp = s.subexp;
                            self.st.saved = s.next.clone();
                        }
                        None => {
                            self.st.track = None;
                        }
                    }
                    push(&mut self.st.stack, path);
                }
                Insn::GenLabel(slot) => {
                    let mut m = Map::new();
                    m.insert(Rc::new("__jq".to_string()), Value::Num(self.labels));
                    self.labels += 1.0;
                    self.st.frame.vars.borrow_mut()[*slot] = Value::obj(m);
                }
                Insn::LabelCheck(slot) => {
                    let e = pop(&mut self.st.stack);
                    let label = self.st.frame.vars.borrow()[*slot].clone();
                    if equal(&e, &label) {
                        backtracking = true;
                    } else {
                        raising = Some(e);
                    }
                }
                Insn::Raise => {
                    let e = pop(&mut self.st.stack);
                    raising = Some(e);
                }
                Insn::Output => {
                    let v = pop(&mut self.st.stack);
                    self.resume = true;
                    return Some(Step::Out(v));
                }
                Insn::Empty => backtracking = true,
            }
        }
    }

    fn enter(&mut self, func: usize, env: Rc<Frame>, args: Vec<Closure>) {
        let n = self.prog.funcs[func].nlocals;
        let frame = Rc::new(Frame { parent: Some(env), vars: RefCell::new(vec![Value::Null; n]), args });
        let code = &self.prog.funcs[self.st.func].code;
        let tail = self.st.pc < code.len() && matches!(code[self.st.pc], Insn::Ret);
        if !tail {
            let node = CNode { func: self.st.func, pc: self.st.pc, frame: self.st.frame.clone(), next: self.st.calls.take() };
            self.st.calls = Some(Rc::new(node));
        }
        self.st.func = func;
        self.st.pc = 0;
        self.st.frame = frame;
    }

    fn getpath(&mut self, input: Value, path: &Value) -> Result<Value, Value> {
        let v = ops::getpath(&input, path)?;
        if self.tracking() {
            if !self.intact(&input) {
                return Err(Value::string(format!("Invalid path expression with result {}", json::to_json_trunc(&input, 30))));
            }
            if let Value::Arr(p) = path {
                let mut t = self.st.track.clone().unwrap_or(Track { path: None, at: Value::Null });
                for k in p.iter() {
                    t.path = Some(Rc::new(PNode { key: k.clone(), parent: t.path.clone() }));
                }
                t.at = v.clone();
                self.st.track = Some(t);
            }
        }
        Ok(v)
    }

    /// Emits element `idx` of a container, leaving a choice point for the rest.
    fn each_step(&mut self, c: Value, idx: usize, pc: usize) -> bool {
        let (key, val, len) = match &c {
            Value::Arr(a) => {
                if idx >= a.len() {
                    return false;
                }
                (Value::Num(idx as f64), a[idx].clone(), a.len())
            }
            Value::Obj(m) => {
                let e = m.entries();
                if idx >= e.len() {
                    return false;
                }
                (Value::Str(e[idx].0.clone()), e[idx].1.clone(), e.len())
            }
            _ => return false,
        };
        if idx + 1 < len {
            let mut st = self.st.clone();
            st.pc = pc;
            self.cps.push(Cp { kind: Kind::Each(c, idx + 1), st });
        }
        self.path_append(key, &val);
        push(&mut self.st.stack, val);
        true
    }

    /// Resumes the newest choice point. `Ok(false)` when none is left.
    fn backtrack(&mut self) -> Result<bool, Value> {
        loop {
            let cp = match self.cps.pop() {
                Some(cp) => cp,
                None => return Ok(false),
            };
            match cp.kind {
                Kind::Fork => {
                    self.st = cp.st;
                    return Ok(true);
                }
                Kind::Try | Kind::TryExit | Kind::Alt => continue,
                Kind::NullVar(f, slot) => {
                    f.vars.borrow_mut()[slot] = Value::Null;
                    continue;
                }
                Kind::Each(c, idx) => {
                    self.st = cp.st;
                    let pc = self.st.pc;
                    if self.each_step(c, idx, pc) {
                        return Ok(true);
                    }
                }
                Kind::Range(cur, end) => {
                    self.st = cp.st;
                    if cur < end {
                        let pc = self.st.pc;
                        self.save(Kind::Range(cur + 1.0, end), pc);
                        push(&mut self.st.stack, Value::Num(cur));
                        return Ok(true);
                    }
                }
            }
        }
    }

    /// Finds the handler for an error: `try` blocks the error was raised inside, and `?//`.
    fn unwind(&mut self, e: Value) -> Result<(), Value> {
        let mut exits = 0usize;
        loop {
            let cp = match self.cps.pop() {
                Some(cp) => cp,
                None => return Err(e),
            };
            match cp.kind {
                Kind::TryExit => exits += 1,
                Kind::Try => {
                    if exits > 0 {
                        exits -= 1;
                        continue;
                    }
                    self.st = cp.st;
                    pop(&mut self.st.stack);
                    push(&mut self.st.stack, e);
                    return Ok(());
                }
                Kind::Alt => {
                    if exits > 0 {
                        continue;
                    }
                    self.st = cp.st;
                    return Ok(());
                }
                Kind::NullVar(f, slot) => {
                    f.vars.borrow_mut()[slot] = Value::Null;
                }
                _ => continue,
            }
        }
    }
}
