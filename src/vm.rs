//! The backtracking interpreter, after jq's execute.c. All state is persistent or
//! heap-allocated, so no jq program can overflow the native stack.

use crate::builtins::{self, Ctx, Raise};
use crate::compile::{Arg, Insn, Program, MOD_SLOTS};
use crate::json;
use crate::ops;
use crate::value::{equal, Map, Value};
use std::cell::RefCell;
use std::rc::Rc;

/// Values a fork froze: shared with saved states, so only read or cloned from.
struct Chunk {
    vals: Vec<Value>,
    below: Option<Rc<Chunk>>,
    below_len: usize,
}

/// The value stack: a local vector on top of frozen chunks. `len` is how much of `shared` is in use.
#[derive(Default)]
struct Stack {
    local: Vec<Value>,
    shared: Option<Rc<Chunk>>,
    len: usize,
}

impl Drop for Chunk {
    // Frees a long chain without recursion.
    fn drop(&mut self) {
        let mut b = self.below.take();
        while let Some(c) = b {
            match Rc::try_unwrap(c) {
                Ok(mut ch) => b = ch.below.take(),
                Err(_) => break,
            }
        }
    }
}

impl Stack {
    /// Moves the local values into a shared chunk, so a saved state can point at them.
    fn freeze(&mut self) {
        if self.local.is_empty() {
            return;
        }
        let vals = std::mem::take(&mut self.local);
        let n = vals.len();
        let c = Chunk { vals, below: self.shared.take(), below_len: self.len };
        self.shared = Some(Rc::new(c));
        self.len = n;
    }

    /// A copy for a saved state; the local values are frozen first.
    fn share(&mut self) -> Stack {
        self.freeze();
        Stack { local: Vec::new(), shared: self.shared.clone(), len: self.len }
    }
}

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

impl State {
    /// A copy to resume later; freezes the stack so both share it.
    fn snapshot(&mut self) -> State {
        State {
            func: self.func,
            pc: self.pc,
            stack: self.stack.share(),
            frame: self.frame.clone(),
            calls: self.calls.clone(),
            track: self.track.clone(),
            subexp: self.subexp,
            saved: self.saved.clone(),
        }
    }
}

enum Kind {
    Fork,
    Try,
    TryExit,
    Alt,
    Each(Value, usize),
    Range(f64, f64),
    NullVar(Rc<Frame>, usize),
    Walk(Box<Walk>, bool),
}

/// A preorder walk: open containers with the next child index, and the keys leading to them.
struct Walk {
    stack: Vec<(Value, usize)>,
    prefix: Vec<Value>,
}

fn has_children(v: &Value) -> bool {
    match v {
        Value::Arr(a) => !a.is_empty(),
        Value::Obj(m) => m.len() > 0,
        _ => false,
    }
}

/// The next node (or its path) after the ones already given.
fn walk_step(w: &mut Walk, paths: bool) -> Option<Value> {
    loop {
        let n = w.stack.len();
        if n == 0 {
            return None;
        }
        let (key, child) = {
            let top = &mut w.stack[n - 1];
            let i = top.1;
            let kc = match &top.0 {
                Value::Arr(a) if i < a.len() => Some((Value::Num(i as f64), a[i].clone())),
                Value::Obj(m) if i < m.len() => {
                    let e = &m.entries()[i];
                    Some((Value::Str(e.0.clone()), e.1.clone()))
                }
                _ => None,
            };
            match kc {
                Some(kc) => {
                    top.1 += 1;
                    kc
                }
                None => {
                    w.stack.pop();
                    w.prefix.truncate(w.stack.len().saturating_sub(1));
                    continue;
                }
            }
        };
        let out = if paths {
            let mut p = Vec::with_capacity(w.prefix.len() + 1);
            p.extend(w.prefix.iter().cloned());
            p.push(key.clone());
            Value::arr(p)
        } else {
            child.clone()
        };
        if has_children(&child) {
            w.stack.push((child, 0));
            if paths {
                w.prefix.push(key);
            }
        }
        return Some(out);
    }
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

#[inline(always)]
fn push(s: &mut Stack, v: Value) {
    s.local.push(v);
}

#[inline(always)]
fn pop(s: &mut Stack) -> Value {
    match s.local.pop() {
        Some(v) => v,
        None => pop_shared(s),
    }
}

/// Pops from the frozen part: takes the chunk back if nothing else holds it, else clones.
fn pop_shared(s: &mut Stack) -> Value {
    loop {
        let mut c = match s.shared.take() {
            Some(c) => c,
            None => return Value::Null,
        };
        if s.len == 0 {
            s.len = c.below_len;
            s.shared = c.below.clone();
            continue;
        }
        if let Some(ch) = Rc::get_mut(&mut c) {
            let mut vals = std::mem::take(&mut ch.vals);
            vals.truncate(s.len);
            s.len = ch.below_len;
            s.shared = ch.below.take();
            let v = vals.pop().unwrap_or(Value::Null);
            s.local = vals;
            return v;
        }
        s.len -= 1;
        let v = c.vals[s.len].clone();
        s.shared = Some(c);
        return v;
    }
}

fn top_ref(s: &Stack) -> Option<&Value> {
    if let Some(v) = s.local.last() {
        return Some(v);
    }
    let mut c = s.shared.as_ref();
    let mut len = s.len;
    while let Some(ch) = c {
        if len > 0 {
            return Some(&ch.vals[len - 1]);
        }
        len = ch.below_len;
        c = ch.below.as_ref();
    }
    None
}

fn top(s: &Stack) -> Value {
    top_ref(s).cloned().unwrap_or(Value::Null)
}

fn is_falsy(s: &Stack) -> bool {
    match top_ref(s) {
        Some(v) => !v.is_truthy(),
        None => true,
    }
}

/// jq's jv_identical: same container, same bits, or same constant.
fn identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) | (Value::True, Value::True) | (Value::False, Value::False) => true,
        (Value::Num(x), Value::Num(y)) => x.to_bits() == y.to_bits(),
        (Value::Lit(x), Value::Lit(y)) => Rc::ptr_eq(x, y),
        (Value::Short(_, i, x), Value::Short(_, j, y)) => i == j && x.to_bits() == y.to_bits(),
        (Value::Dec(f, n, i, x), Value::Dec(g, o, j, y)) => i == j && x == y && f == g && n == o,
        (Value::Str(x), Value::Str(y)) => Rc::ptr_eq(x, y),
        // Inline strings have no address; equal bytes stand in for the same string.
        (Value::Tiny(n, x), Value::Tiny(m, y)) => n == m && x == y,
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

const M_IDX: usize = 1;
const M_DELS: usize = 2;
const M_DEPTH: usize = 3;
const M_ODD: usize = 4;
const M_TAKEN: usize = 5;
const M_LABEL: usize = 6;
const M_KEYS: usize = 7;

fn iterate_error(c: &Value) -> Value {
    Value::string(format!("Cannot iterate over {} ({})", c.type_name(), json::to_json_trunc(c, 15)))
}

/// `getpath(p)`, moving a one-key value out of the root so the update can change it in place.
fn take_at(root: Value, p: &Value) -> Result<(Value, Value), Value> {
    if let Value::Arr(keys) = p {
        if keys.len() == 1 {
            let mut root = root;
            if let Some(v) = take_key(&mut root, &keys[0]) {
                return Ok((root, v));
            }
            let v = ops::getpath(&root, p)?;
            return Ok((root, v));
        }
    }
    let v = ops::getpath(&root, p)?;
    Ok((root, v))
}

fn take_key(root: &mut Value, k: &Value) -> Option<Value> {
    match (root, k) {
        (Value::Obj(m), Value::Str(_) | Value::Tiny(..)) => {
            let key = k.as_str().unwrap_or("");
            if !m.contains_key(key) {
                return None;
            }
            Rc::make_mut(m).get_mut(key).map(|v| std::mem::replace(v, Value::Null))
        }
        (Value::Arr(a), Value::Num(x) | Value::Short(_, _, x)) => {
            let n = a.len() as f64;
            let i = if *x < 0.0 { *x + n } else { *x };
            if i < 0.0 || i >= n {
                return None;
            }
            Some(std::mem::replace(&mut Rc::make_mut(a)[i as usize], Value::Null))
        }
        _ => None,
    }
}

fn take_elem(c: &mut Value, idx: usize) -> Option<Value> {
    match c {
        Value::Arr(a) if idx < a.len() => Some(std::mem::replace(&mut Rc::make_mut(a)[idx], Value::Null)),
        Value::Obj(m) if idx < m.len() => Some(std::mem::replace(Rc::make_mut(m).value_at_mut(idx), Value::Null)),
        _ => None,
    }
}

fn put_elem(c: &mut Value, idx: usize, v: Value) {
    match c {
        Value::Arr(a) => Rc::make_mut(a)[idx] = v,
        Value::Obj(m) => *Rc::make_mut(m).value_at_mut(idx) = v,
        _ => {}
    }
}

fn clear_slots(vars: &mut Vec<Value>, slot: usize, root: Value, idx: Value) {
    let mut i = 0;
    while i < MOD_SLOTS {
        vars[slot + i] = Value::Null;
        i += 1;
    }
    vars[slot] = root;
    vars[slot + M_IDX] = idx;
}

fn each_key_at(vars: &Vec<Value>, slot: usize) -> Option<Value> {
    let idx = vars[slot + M_IDX].as_f64().unwrap_or(0.0) as usize;
    match (&vars[slot + M_KEYS], &vars[slot]) {
        (Value::Arr(ks), _) => ks.get(idx).cloned(),
        (_, Value::Arr(a)) if idx < a.len() => Some(Value::Num(idx as f64)),
        (_, Value::Obj(m)) if idx < m.len() => Some(Value::Str(m.entries()[idx].0.clone())),
        _ => None,
    }
}

/// The current path: `p`, or `[key]` for `.[]`.
fn path_of(vars: &Vec<Value>, slot: usize, p: &Value) -> Value {
    match p {
        Value::Null => Value::arr(vec![each_key_at(vars, slot).unwrap_or(Value::Null)]),
        _ => p.clone(),
    }
}

fn prepend(k: f64, p: &Value) -> Value {
    let mut keys = vec![Value::Num(k)];
    if let Value::Arr(a) = p {
        keys.extend(a.iter().cloned());
    }
    Value::arr(keys)
}

/// Leaves the normal state: keeps the keys `.[]` still has to visit, drops the rest.
fn go_odd(vars: &mut Vec<Value>, slot: usize) {
    if matches!(vars[slot + M_IDX], Value::Num(_)) && matches!(vars[slot + M_KEYS], Value::Null) {
        let mut keys = Vec::new();
        match &vars[slot] {
            Value::Arr(a) => {
                let mut i = 0;
                while i < a.len() {
                    keys.push(Value::Num(i as f64));
                    i += 1;
                }
            }
            Value::Obj(m) => {
                for (k, _) in m.entries() {
                    keys.push(Value::Str(k.clone()));
                }
            }
            _ => {}
        }
        vars[slot + M_KEYS] = Value::arr(keys);
    }
    vars[slot] = Value::Null;
    vars[slot + M_DELS] = Value::Null;
}

fn frame_ref(f: &Rc<Frame>, level: usize) -> &Rc<Frame> {
    let mut cur = f;
    let mut i = 0;
    while i < level {
        if let Some(p) = &cur.parent {
            cur = p;
        }
        i += 1;
    }
    cur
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
        let st = State { func: main, pc: 0, stack: Stack::default(), frame, calls: None, track: None, subexp: 0, saved: None };
        Vm { prog, st, cps: Vec::new(), done: true, resume: false, labels: 0.0, halted: false, ctx }
    }

    /// Starts the program on a new input.
    pub fn start(&mut self, input: Value) {
        self.cps.clear();
        let mut root = self.st.frame.clone();
        while let Some(p) = root.parent.clone() {
            root = p;
        }
        self.st = State { func: self.prog.main, pc: 0, stack: Stack::default(), frame: root, calls: None, track: None, subexp: 0, saved: None };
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

    /// A fork whose saved state has null in place of the top. The top stays out of the frozen
    /// part, so it is not shared with the saved state.
    #[inline(never)]
    fn fork_null(&mut self, t: usize) {
        let v = if top_ref(&self.st.stack).is_some() { Some(pop(&mut self.st.stack)) } else { None };
        let mut st = self.st.snapshot();
        st.pc = t;
        if v.is_none() {
            pop(&mut st.stack);
        }
        push(&mut st.stack, Value::Null);
        if let Some(v) = v {
            push(&mut self.st.stack, v);
        }
        self.cps.push(Cp { kind: Kind::Fork, st });
    }

    /// Resumes a saved state, keeping the local stack's buffer.
    fn restore(&mut self, st: State) {
        let mut buf = std::mem::take(&mut self.st.stack.local);
        buf.clear();
        self.st = st;
        if self.st.stack.local.is_empty() {
            self.st.stack.local = buf;
        }
    }

    fn save(&mut self, kind: Kind, pc: usize) {
        let mut st = self.st.snapshot();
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
        let prog = self.prog.clone();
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
            let insn = &prog.funcs[self.st.func].code[self.st.pc];
            self.st.pc += 1;
            match insn {
                Insn::Dup => {
                    let v = top(&self.st.stack);
                    push(&mut self.st.stack, v);
                }
                Insn::DupNull => {
                    let v = pop(&mut self.st.stack);
                    push(&mut self.st.stack, Value::Null);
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
                        (Value::Null, _) | (Value::Arr(_), _) | (Value::Str(_), _) | (Value::Tiny(..), _) | (Value::Bytes(_), _) => ops::get(&t, &k),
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
                                raising = Some(iterate_error(&c));
                            }
                        }
                    }
                }
                Insn::Fork(t) => {
                    self.save(Kind::Fork, *t);
                }
                Insn::ForkNull(t) => self.fork_null(*t),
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
                    let v = frame_ref(&self.st.frame, *level).vars.borrow()[*slot].clone();
                    push(&mut self.st.stack, v);
                }
                Insn::UnderV(level, slot) => {
                    let t = pop(&mut self.st.stack);
                    let v = frame_ref(&self.st.frame, *level).vars.borrow()[*slot].clone();
                    push(&mut self.st.stack, v);
                    push(&mut self.st.stack, t);
                }
                Insn::UnderK(k) => {
                    let t = pop(&mut self.st.stack);
                    push(&mut self.st.stack, k.clone());
                    push(&mut self.st.stack, t);
                }
                Insn::Binop(id) => {
                    drop(pop(&mut self.st.stack));
                    let a = pop(&mut self.st.stack);
                    let b = pop(&mut self.st.stack);
                    self.ctx.release(&a);
                    match builtins::call2(*id, a, b) {
                        Ok(v) => push(&mut self.st.stack, v),
                        Err(Raise::Error(e)) => raising = Some(e),
                        Err(_) => backtracking = true,
                    }
                }
                Insn::LoadVN(level, slot) => {
                    pop(&mut self.st.stack);
                    let v = std::mem::replace(&mut frame_ref(&self.st.frame, *level).vars.borrow_mut()[*slot], Value::Null);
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
                        (Value::Obj(mut m), k @ (Value::Str(_) | Value::Tiny(..))) => {
                            Rc::make_mut(&mut m).set(&k, v);
                            push(&mut self.st.stack, Value::Obj(m));
                            push(&mut self.st.stack, stktop);
                        }
                        (Value::Obj(mut m), Value::Bytes(b)) => {
                            Rc::make_mut(&mut m).set(&Value::string(json::utf8_lossy(b.to_vec())), v);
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
                Insn::Walk(paths) => {
                    let v = pop(&mut self.st.stack);
                    let mut w = Walk { stack: Vec::new(), prefix: Vec::new() };
                    if has_children(&v) {
                        w.stack.push((v.clone(), 0));
                    }
                    let out = if *paths { walk_step(&mut w, true) } else { Some(v) };
                    match out {
                        Some(out) => {
                            if !w.stack.is_empty() {
                                let pc = self.st.pc;
                                self.save(Kind::Walk(Box::new(w), *paths), pc);
                            }
                            push(&mut self.st.stack, out);
                        }
                        None => backtracking = true,
                    }
                }
                Insn::Native(id, nargs) => {
                    let input = pop(&mut self.st.stack);
                    if builtins::mutates(*id) {
                        self.ctx.release(&input);
                    } else if builtins::consumes(*id) {
                        self.ctx.release_part(&input);
                    }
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
                            Arg::Param(l, i) => frame_ref(&self.st.frame, *l).args[*i].clone(),
                        });
                    }
                    self.enter(*func, env, closures);
                }
                Insn::CallParam(level, idx) => {
                    let c = frame_ref(&self.st.frame, *level).args[*idx].clone();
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
                Insn::ModGet(p, slot, none) => {
                    let root = pop(&mut self.st.stack);
                    self.ctx.release(&root);
                    clear_slots(&mut self.st.frame.vars.borrow_mut(), *slot, root, Value::Null);
                    match self.mod_begin(*slot, p, *none) {
                        Ok(v) => push(&mut self.st.stack, v),
                        Err(e) => raising = Some(e),
                    }
                }
                Insn::EachModStart(slot) => {
                    let c = pop(&mut self.st.stack);
                    self.ctx.release(&c);
                    if !matches!(c, Value::Arr(_) | Value::Obj(_)) {
                        raising = Some(iterate_error(&c));
                        continue;
                    }
                    clear_slots(&mut self.st.frame.vars.borrow_mut(), *slot, c, Value::Num(0.0));
                }
                Insn::EachModNext(slot, done, none) => match self.each_key(*slot) {
                    Some(_) => match self.mod_begin(*slot, &Value::Null, *none) {
                        Ok(v) => push(&mut self.st.stack, v),
                        Err(e) => raising = Some(e),
                    },
                    None => self.st.pc = *done,
                },
                Insn::ModPut(p, slot, next) => {
                    let v = pop(&mut self.st.stack);
                    match self.mod_put(*slot, p, v) {
                        Ok(true) => {}
                        Ok(false) => self.mod_next(*slot, *next),
                        Err(e) => raising = Some(e),
                    }
                }
                Insn::ModDel(p, slot, next) => match self.mod_del(*slot, p) {
                    Ok(()) => self.mod_next(*slot, *next),
                    Err(e) => raising = Some(e),
                },
                Insn::ModEnd(slot) => match self.mod_end(*slot) {
                    Ok(v) => push(&mut self.st.stack, v),
                    Err(e) => raising = Some(e),
                },
            }
        }
    }

    // A fast `|=` runs builtin.jq's `_modify` as a state machine; its `[root, dels]` lives in two
    // slots, or as a real value in M_ODD once a `?//` in `f` catches the label break (jq quirk).

    /// Starts one path: jq's `label $out` and `$dot[0] | getpath($p)`. `p` is null for `.[]`.
    fn mod_begin(&mut self, slot: usize, p: &Value, none: usize) -> Result<Value, Value> {
        let v = {
            let mut vars = self.st.frame.vars.borrow_mut();
            let v = if !matches!(vars[slot + M_ODD], Value::Null) {
                let first = ops::get(&vars[slot + M_ODD], &Value::Num(0.0))?;
                ops::getpath(&first, &path_of(&vars, slot, p))?
            } else if matches!(p, Value::Null) {
                let idx = vars[slot + M_IDX].as_f64().unwrap_or(0.0) as usize;
                take_elem(&mut vars[slot], idx).unwrap_or(Value::Null)
            } else {
                let root = std::mem::replace(&mut vars[slot], Value::Null);
                let (root, v) = take_at(root, p)?;
                vars[slot] = root;
                v
            };
            vars[slot + M_TAKEN] = Value::False;
            vars[slot + M_LABEL] = Value::Num(self.labels);
            vars[slot + M_DEPTH] = Value::Num(self.cps.len() as f64);
            v
        };
        self.labels += 1.0;
        self.save(Kind::Fork, none);
        Ok(v)
    }

    /// The key of the next `.[]` element, or `None` when all are done.
    fn each_key(&self, slot: usize) -> Option<Value> {
        let vars = self.st.frame.vars.borrow();
        each_key_at(&vars, slot)
    }

    /// An output of `f`: jq's `setpath([0] + $p; $v)` on `$$$$dot`, then `break $out`.
    /// `Ok(true)` when that break was caught inside `f`, which then runs on.
    fn mod_put(&mut self, slot: usize, p: &Value, v: Value) -> Result<bool, Value> {
        let depth = {
            let mut vars = self.st.frame.vars.borrow_mut();
            let taken = matches!(vars[slot + M_TAKEN], Value::True);
            vars[slot + M_TAKEN] = Value::True;
            let normal = matches!(vars[slot + M_ODD], Value::Null);
            if normal && !taken && matches!(p, Value::Null) {
                let idx = vars[slot + M_IDX].as_f64().unwrap_or(0.0) as usize;
                put_elem(&mut vars[slot], idx, v);
            } else if normal && !taken {
                let root = std::mem::replace(&mut vars[slot], Value::Null);
                vars[slot] = ops::setpath(root, p, v)?;
            } else {
                let path = path_of(&vars, slot, p);
                let dot = if taken { Value::Null } else { std::mem::replace(&mut vars[slot + M_ODD], Value::Null) };
                let odd = ops::setpath(dot, &prepend(0.0, &path), v)?;
                go_odd(&mut vars, slot);
                vars[slot + M_ODD] = odd;
            }
            vars[slot + M_DEPTH].as_f64().unwrap_or(0.0) as usize
        };
        Ok(self.break_to(depth, slot))
    }

    /// `f` had no output: jq's `$$$$dot | setpath([1, (.[1] | length)]; $p)`.
    fn mod_del(&mut self, slot: usize, p: &Value) -> Result<(), Value> {
        let mut vars = self.st.frame.vars.borrow_mut();
        let path = path_of(&vars, slot, p);
        let taken = matches!(vars[slot + M_TAKEN], Value::True);
        if matches!(vars[slot + M_ODD], Value::Null) && !taken {
            let dels = std::mem::replace(&mut vars[slot + M_DELS], Value::Null);
            vars[slot + M_DELS] = match dels {
                Value::Arr(mut d) => {
                    Rc::make_mut(&mut d).push(path);
                    Value::Arr(d)
                }
                _ => Value::arr(vec![path]),
            };
            return Ok(());
        }
        let dot = if taken { Value::Null } else { std::mem::replace(&mut vars[slot + M_ODD], Value::Null) };
        let n = match builtins::length(&ops::get(&dot, &Value::Num(1.0))?) {
            Ok(n) => n.as_f64().unwrap_or(0.0),
            Err(Raise::Error(e)) => return Err(e),
            Err(_) => 0.0,
        };
        let odd = ops::setpath(dot, &Value::arr(vec![Value::Num(1.0), Value::Num(n)]), path)?;
        go_odd(&mut vars, slot);
        vars[slot + M_ODD] = odd;
        Ok(())
    }

    fn mod_next(&mut self, slot: usize, next: usize) {
        let mut vars = self.st.frame.vars.borrow_mut();
        let idx = vars[slot + M_IDX].as_f64().unwrap_or(0.0);
        vars[slot + M_IDX] = Value::Num(idx + 1.0);
        self.st.pc = next;
    }

    /// The reduce's result: `$dot[0] | delpaths($dot[1])`.
    fn mod_end(&mut self, slot: usize) -> Result<Value, Value> {
        let mut vars = self.st.frame.vars.borrow_mut();
        let root = std::mem::replace(&mut vars[slot], Value::Null);
        let dels = std::mem::replace(&mut vars[slot + M_DELS], Value::Null);
        let odd = std::mem::replace(&mut vars[slot + M_ODD], Value::Null);
        vars[slot + M_KEYS] = Value::Null;
        if !matches!(odd, Value::Null) {
            let first = ops::get(&odd, &Value::Num(0.0))?;
            return ops::delpaths(first, &ops::get(&odd, &Value::Num(1.0))?);
        }
        match dels {
            Value::Null => Ok(root),
            d => ops::delpaths(root, &d),
        }
    }

    /// Unwinds `break $out` down to the path's start, as `unwind` would. `true` if caught.
    fn break_to(&mut self, depth: usize, slot: usize) -> bool {
        let mut exits = 0usize;
        while self.cps.len() > depth {
            let cp = match self.cps.pop() {
                Some(cp) => cp,
                None => break,
            };
            match cp.kind {
                Kind::TryExit => exits += 1,
                Kind::Try => {
                    if exits > 0 {
                        exits -= 1;
                        continue;
                    }
                    let id = self.st.frame.vars.borrow()[slot + M_LABEL].clone();
                    let mut m = Map::new();
                    m.insert(Rc::new("__jq".to_string()), id);
                    self.restore(cp.st);
                    pop(&mut self.st.stack);
                    push(&mut self.st.stack, Value::obj(m));
                    return true;
                }
                // jq's DESTRUCTURE_ALT catches errors that passed a TRY_END too.
                Kind::Alt => {
                    self.restore(cp.st);
                    return true;
                }
                Kind::NullVar(f, s) => f.vars.borrow_mut()[s] = Value::Null,
                _ => {}
            }
        }
        false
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
    /// Takes elements out of a container nothing else holds, so each one stays unshared.
    fn each_step(&mut self, mut c: Value, idx: usize, pc: usize) -> bool {
        if idx == 0 {
            self.ctx.opened(&c);
        }
        let (key, val, len) = match &mut c {
            Value::Arr(a) => {
                if idx >= a.len() {
                    return false;
                }
                let len = a.len();
                let v = match Rc::get_mut(a) {
                    Some(items) => std::mem::replace(&mut items[idx], Value::Null),
                    None => a[idx].clone(),
                };
                (Value::Num(idx as f64), v, len)
            }
            Value::Obj(m) => {
                let len = m.len();
                if idx >= len {
                    return false;
                }
                let key = Value::Str(m.entries()[idx].0.clone());
                let v = match Rc::get_mut(m) {
                    Some(map) => std::mem::replace(map.value_at_mut(idx), Value::Null),
                    None => m.entries()[idx].1.clone(),
                };
                (key, v, len)
            }
            _ => return false,
        };
        if idx + 1 < len {
            let mut st = self.st.snapshot();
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
                    self.restore(cp.st);
                    return Ok(true);
                }
                Kind::Try | Kind::TryExit | Kind::Alt => continue,
                Kind::NullVar(f, slot) => {
                    f.vars.borrow_mut()[slot] = Value::Null;
                    continue;
                }
                Kind::Each(c, idx) => {
                    self.restore(cp.st);
                    let pc = self.st.pc;
                    if self.each_step(c, idx, pc) {
                        return Ok(true);
                    }
                }
                Kind::Walk(mut w, paths) => {
                    self.restore(cp.st);
                    if let Some(out) = walk_step(&mut w, paths) {
                        if !w.stack.is_empty() {
                            let pc = self.st.pc;
                            self.save(Kind::Walk(w, paths), pc);
                        }
                        push(&mut self.st.stack, out);
                        return Ok(true);
                    }
                }
                Kind::Range(cur, end) => {
                    self.restore(cp.st);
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
                    self.restore(cp.st);
                    pop(&mut self.st.stack);
                    push(&mut self.st.stack, e);
                    return Ok(());
                }
                // jq's DESTRUCTURE_ALT catches errors that passed a TRY_END too.
                Kind::Alt => {
                    self.restore(cp.st);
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
