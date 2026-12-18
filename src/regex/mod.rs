mod parse;
mod tables;
mod unicode;

#[cfg(test)]
mod tests;

use parse::{Anchor, Class, Node, INF};

/// One capture group of a match; offset -1 means the group did not take part.
pub struct Capture {
    pub offset: i64,
    pub length: i64,
    pub string: Option<String>,
    pub name: Option<String>,
}

/// One match, with offsets and lengths in code points as jq reports them.
pub struct Match {
    pub offset: i64,
    pub length: i64,
    pub string: String,
    pub captures: Vec<Capture>,
}

#[derive(Clone)]
enum Inst {
    Str(Vec<u8>),
    StrIc(Vec<u32>),
    Class(usize),
    Word(bool),
    Any(bool),
    TrueAny,
    Anchor(Anchor),
    Split(usize, usize),
    Jmp(usize),
    Save(usize),
    Look(bool, bool, usize, Option<usize>),
    Atomic(usize),
    CondTry(usize, usize),
    Succeed,
    Backref(Vec<usize>, bool, Option<i64>),
    Checker(Vec<usize>, usize),
    Keep,
    Fail,
    Match,
    CntInit(usize),
    CntLoop(usize, i64, i64, bool, usize),
    CntInc(usize),
    EmptyMark(usize),
    EmptyCheck(usize, usize),
}

/// A compiled pattern.
pub struct Regex {
    prog: Vec<Inst>,
    classes: Vec<Class>,
    nregs: usize,
    nslots: usize,
    names: Vec<Option<String>>,
    opts: u32,
    memo_ok: bool,
    word: Vec<(u32, u32)>,
    ext_pict: Vec<(u32, u32)>,
}

// Compiled size above which counted repeats use counters instead of copies.
const EXPAND_LIMIT: usize = 20000;
// Memo bitset size cap, in bits (32 MiB).
const MEMO_LIMIT: usize = 1 << 28;
const MIN_BUDGET: u64 = 100_000_000;

/// Compiles `pat` with jq's flag letters (g is handled by the caller).
pub fn compile(pat: &str, flags: &str) -> Result<Regex, String> {
    // jq uses ONIG_SYNTAX_PERL_NT, whose default option is SINGLELINE.
    let mut opts = parse::OPT_SINGLELINE;
    for c in flags.chars() {
        match c {
            'i' => opts |= parse::OPT_IGNORECASE,
            'x' => opts |= parse::OPT_EXTEND,
            'm' => opts |= parse::OPT_MULTILINE,
            's' => opts |= parse::OPT_SINGLELINE,
            'p' => opts |= parse::OPT_MULTILINE | parse::OPT_SINGLELINE,
            'l' => opts |= parse::OPT_FIND_LONGEST,
            'n' => opts |= parse::OPT_FIND_NOT_EMPTY,
            _ => {}
        }
    }
    let parsed = match parse::parse(pat, opts) {
        Ok(p) => p,
        Err(e) => return Err(format!("Regex failure: {}", e)),
    };
    let mut names: Vec<Option<String>> = Vec::new();
    let mut i = 0;
    while i <= parsed.num_mem {
        names.push(None);
        i += 1;
    }
    for (name, groups) in parsed.names.iter() {
        for g in groups.iter() {
            if *g < names.len() {
                names[*g] = Some(name.clone());
            }
        }
    }
    let mut c = Compiler { prog: Vec::new(), classes: Vec::new(), nregs: 0, memo_ok: true };
    c.emit(&parsed.root);
    c.prog.push(Inst::Match);
    Ok(Regex {
        prog: c.prog,
        classes: c.classes,
        nregs: c.nregs,
        nslots: 2 * (parsed.num_mem + 1),
        names,
        opts,
        memo_ok: c.memo_ok,
        word: unicode::ctype_ranges(unicode::CT_WORD),
        ext_pict: unicode::decode(tables::PROP_DATA[tables::EXT_PICT_DATA]),
    })
}

struct Compiler {
    prog: Vec<Inst>,
    classes: Vec<Class>,
    nregs: usize,
    memo_ok: bool,
}

fn nullable(n: &Node) -> bool {
    match n {
        Node::Empty | Node::Anchor(_) | Node::Look(..) | Node::Keep => true,
        Node::Str(v, _) => v.is_empty(),
        Node::Class(_) | Node::Word(_) | Node::Any(_) | Node::TrueAny | Node::Fail => false,
        Node::List(v) => {
            for x in v.iter() {
                if !nullable(x) {
                    return false;
                }
            }
            true
        }
        Node::Alt(v) => {
            for x in v.iter() {
                if nullable(x) {
                    return true;
                }
            }
            false
        }
        Node::Quant(q) => q.lower == 0 || nullable(&q.body),
        Node::Capture(_, b) | Node::Atomic(b) => nullable(b),
        Node::Backref(_) | Node::Checker(_) | Node::IfElse(_) => true,
    }
}

/// Upper bound on the code points `n` consumes, if bounded.
fn max_len(n: &Node) -> Option<usize> {
    match n {
        Node::Empty | Node::Anchor(_) | Node::Look(..) | Node::Keep | Node::Fail => Some(0),
        Node::Str(v, _) => Some(v.len()),
        Node::Class(_) | Node::Word(_) | Node::Any(_) | Node::TrueAny => Some(1),
        Node::List(v) => {
            let mut t = 0usize;
            for x in v.iter() {
                t = t.checked_add(max_len(x)?)?;
            }
            Some(t)
        }
        Node::Alt(v) => {
            let mut t = 0usize;
            for x in v.iter() {
                let m = max_len(x)?;
                if m > t {
                    t = m;
                }
            }
            Some(t)
        }
        Node::Quant(q) => {
            if q.upper == INF {
                if max_len(&q.body)? == 0 { Some(0) } else { None }
            } else {
                max_len(&q.body)?.checked_mul(q.upper as usize)
            }
        }
        Node::Capture(_, b) | Node::Atomic(b) => max_len(b),
        Node::IfElse(ie) => {
            let a = match &ie.then { Some(t) => max_len(t)?, None => 0 };
            let b = match &ie.els { Some(t) => max_len(t)?, None => 0 };
            let c = match &ie.cond { Node::Checker(_) => 0, other => max_len(other)? };
            Some(c + if a > b { a } else { b })
        }
        Node::Backref(_) | Node::Checker(_) => None,
    }
}

fn size(n: &Node) -> usize {
    match n {
        Node::List(v) | Node::Alt(v) => {
            let mut t: usize = 2;
            for x in v.iter() {
                t = t.saturating_add(size(x)).saturating_add(2);
            }
            t
        }
        Node::Quant(q) => {
            let b = size(&q.body);
            let k = if q.upper == INF { q.lower as usize + 1 } else { q.upper as usize };
            b.saturating_add(3).saturating_mul(k.max(1))
        }
        Node::Capture(_, b) | Node::Atomic(b) | Node::Look(_, _, b) => size(b).saturating_add(3),
        Node::IfElse(ie) => {
            let mut t = size(&ie.cond) + 4;
            if let Some(x) = &ie.then {
                t = t.saturating_add(size(x));
            }
            if let Some(x) = &ie.els {
                t = t.saturating_add(size(x));
            }
            t
        }
        _ => 1,
    }
}

impl Compiler {
    fn pc(&self) -> usize {
        self.prog.len()
    }

    fn reg(&mut self) -> usize {
        self.nregs += 1;
        self.memo_ok = false;
        self.nregs - 1
    }

    fn emit(&mut self, n: &Node) {
        match n {
            Node::Empty => {}
            Node::Str(v, ic) => {
                if v.is_empty() {
                } else if *ic {
                    let mut f = Vec::new();
                    let mut i = 0;
                    while i < v.len() {
                        let l = parse::enc_len(v[i]).min(v.len() - i);
                        unicode::push_fold(parse::decode_raw(&v[i..i + l]), &mut f);
                        i += l;
                    }
                    self.prog.push(Inst::StrIc(f));
                } else {
                    self.prog.push(Inst::Str(v.clone()));
                }
            }
            Node::Class(c) => {
                self.classes.push((**c).clone());
                self.prog.push(Inst::Class(self.classes.len() - 1));
            }
            Node::Word(not) => self.prog.push(Inst::Word(*not)),
            Node::Any(ml) => self.prog.push(Inst::Any(*ml)),
            Node::TrueAny => self.prog.push(Inst::TrueAny),
            Node::Anchor(a) => self.prog.push(Inst::Anchor(*a)),
            Node::Keep => self.prog.push(Inst::Keep),
            Node::Fail => self.prog.push(Inst::Fail),
            Node::List(v) => {
                for x in v.iter() {
                    self.emit(x);
                }
            }
            Node::Alt(v) => self.alt(v, 0),
            Node::Capture(i, b) => {
                self.prog.push(Inst::Save(2 * i));
                self.emit(b);
                self.prog.push(Inst::Save(2 * i + 1));
            }
            Node::Look(ahead, neg, b) => {
                self.memo_ok = false;
                let at = self.pc();
                self.prog.push(Inst::Fail);
                self.emit(b);
                self.prog.push(Inst::Succeed);
                let back = if *ahead { None } else { max_len(b) };
                self.prog[at] = Inst::Look(*ahead, *neg, self.pc(), back);
            }
            Node::Atomic(b) => {
                self.memo_ok = false;
                let at = self.pc();
                self.prog.push(Inst::Fail);
                self.emit(b);
                self.prog.push(Inst::Succeed);
                self.prog[at] = Inst::Atomic(self.pc());
            }
            Node::Backref(b) => {
                self.memo_ok = false;
                self.prog.push(Inst::Backref(b.refs.clone(), b.ignorecase, b.level));
            }
            Node::Checker(b) => {
                // A bare checker succeeds when any referenced group is set.
                self.memo_ok = false;
                let at = self.pc();
                self.prog.push(Inst::Checker(b.refs.clone(), at + 2));
                self.prog.push(Inst::Jmp(at + 3));
                self.prog.push(Inst::Fail);
            }
            Node::IfElse(ie) => self.if_else(ie),
            Node::Quant(q) => self.quant(q),
        }
    }

    fn alt(&mut self, v: &[Node], i: usize) {
        if i + 1 >= v.len() {
            if i < v.len() {
                self.emit(&v[i]);
            }
            return;
        }
        let split = self.pc();
        self.prog.push(Inst::Fail);
        self.emit(&v[i]);
        let jmp = self.pc();
        self.prog.push(Inst::Fail);
        let second = self.pc();
        self.alt(v, i + 1);
        let end = self.pc();
        self.prog[split] = Inst::Split(split + 1, second);
        self.prog[jmp] = Inst::Jmp(end);
    }

    fn if_else(&mut self, ie: &parse::IfElse) {
        self.memo_ok = false;
        let at = self.pc();
        self.prog.push(Inst::Fail);
        match &ie.cond {
            Node::Checker(b) => {
                // Checker jumps to `no` when no referenced group is set.
                if let Some(t) = &ie.then {
                    self.emit(t);
                }
                let jmp = self.pc();
                self.prog.push(Inst::Fail);
                let no = self.pc();
                if let Some(e) = &ie.els {
                    self.emit(e);
                }
                let end = self.pc();
                self.prog[at] = Inst::Checker(b.refs.clone(), no);
                self.prog[jmp] = Inst::Jmp(end);
            }
            cond => {
                // Oniguruma runs a non-checker condition atomically and lets it consume.
                self.emit(cond);
                self.prog.push(Inst::Succeed);
                let yes = self.pc();
                if let Some(t) = &ie.then {
                    self.emit(t);
                }
                let jmp = self.pc();
                self.prog.push(Inst::Fail);
                let no = self.pc();
                if let Some(e) = &ie.els {
                    self.emit(e);
                }
                let end = self.pc();
                self.prog[at] = Inst::CondTry(yes, no);
                self.prog[jmp] = Inst::Jmp(end);
            }
        }
    }

    fn quant(&mut self, q: &parse::Quant) {
        if q.upper == 0 {
            return;
        }
        let null = nullable(&q.body);
        let bsize = size(&q.body);
        let copies = if q.upper == INF { q.lower as usize + 1 } else { q.upper as usize };
        if bsize.saturating_mul(copies) <= EXPAND_LIMIT {
            let mut i = 0;
            while i < q.lower {
                self.emit(&q.body);
                i += 1;
            }
            if q.upper == INF {
                self.star(&q.body, q.greedy, null);
            } else {
                self.optional_chain(&q.body, q.upper - q.lower, q.greedy);
            }
            return;
        }
        let r = self.reg();
        let e = if null { Some(self.reg()) } else { None };
        self.prog.push(Inst::CntInit(r));
        let lp = self.pc();
        self.prog.push(Inst::Fail);
        if let Some(e) = e {
            self.prog.push(Inst::EmptyMark(e));
        }
        self.emit(&q.body);
        let chk = self.pc();
        if e.is_some() {
            self.prog.push(Inst::Fail);
        }
        self.prog.push(Inst::CntInc(r));
        self.prog.push(Inst::Jmp(lp));
        let exit = self.pc();
        self.prog[lp] = Inst::CntLoop(r, q.lower, q.upper, q.greedy, exit);
        if let Some(e) = e {
            self.prog[chk] = Inst::EmptyCheck(e, exit);
        }
    }

    fn star(&mut self, body: &Node, greedy: bool, null: bool) {
        let e = if null { Some(self.reg()) } else { None };
        let lp = self.pc();
        self.prog.push(Inst::Fail);
        if let Some(e) = e {
            self.prog.push(Inst::EmptyMark(e));
        }
        self.emit(body);
        let chk = self.pc();
        if e.is_some() {
            self.prog.push(Inst::Fail);
        }
        self.prog.push(Inst::Jmp(lp));
        let exit = self.pc();
        self.prog[lp] = if greedy { Inst::Split(lp + 1, exit) } else { Inst::Split(exit, lp + 1) };
        if let Some(e) = e {
            self.prog[chk] = Inst::EmptyCheck(e, exit);
        }
    }

    fn optional_chain(&mut self, body: &Node, n: i64, greedy: bool) {
        let mut splits = Vec::new();
        let mut i = 0;
        while i < n {
            splits.push(self.pc());
            self.prog.push(Inst::Fail);
            self.emit(body);
            i += 1;
        }
        let end = self.pc();
        for s in splits.iter() {
            self.prog[*s] = if greedy { Inst::Split(*s + 1, end) } else { Inst::Split(end, *s + 1) };
        }
    }
}

enum Bt {
    Branch(usize, usize),
    Slot(usize, i64),
    Reg(usize, i64),
    Slots(Vec<i64>),
    Regs(Vec<i64>),
    KeepAt(usize),
}

struct Vm<'a> {
    re: &'a Regex,
    s: &'a [u8],
    slots: Vec<i64>,
    regs: Vec<i64>,
    keep: usize,
    search_start: usize,
    steps: u64,
    budget: u64,
    memo: Vec<u64>,
    touched: Vec<usize>,
    use_memo: bool,
    best: Option<(usize, usize, Vec<i64>)>,
}

fn char_at(s: &[u8], pos: usize) -> (u32, usize) {
    let l = parse::enc_len(s[pos]).min(s.len() - pos);
    (parse::decode_raw(&s[pos..pos + l]), l)
}

fn prev_start(s: &[u8], pos: usize) -> usize {
    let mut p = pos - 1;
    while p > 0 && s[p] & 0xC0 == 0x80 {
        p -= 1;
    }
    p
}

impl<'a> Vm<'a> {
    fn is_word(&self, c: u32) -> bool {
        if c < 128 {
            let b = c as u8;
            return b.is_ascii_alphanumeric() || b == b'_';
        }
        unicode::in_ranges(&self.re.word, c)
    }

    fn word_before(&self, pos: usize) -> bool {
        pos > 0 && self.is_word(char_at(self.s, prev_start(self.s, pos)).0)
    }

    fn word_after(&self, pos: usize) -> bool {
        pos < self.s.len() && self.is_word(char_at(self.s, pos).0)
    }

    fn gcb(&self, pos: usize) -> u32 {
        unicode::egcb_type(char_at(self.s, pos).0)
    }

    fn ext_pict(&self, pos: usize) -> bool {
        unicode::in_ranges(&self.re.ext_pict, char_at(self.s, pos).0)
    }

    // Extended grapheme cluster boundary per UAX #29 (GB1-GB13).
    fn seg_boundary(&self, pos: usize) -> bool {
        let s = self.s;
        if pos == 0 || pos >= s.len() {
            return true;
        }
        let pp = prev_start(s, pos);
        let a = self.gcb(pp);
        let b = self.gcb(pos);
        if a == 1 && b == 2 {
            return false;
        }
        if a == 1 || a == 2 || a == 3 || b == 1 || b == 2 || b == 3 {
            return true;
        }
        if a == 13 && (b == 13 || b == 17 || b == 14 || b == 15) {
            return false;
        }
        if (a == 14 || a == 17) && (b == 17 || b == 16) {
            return false;
        }
        if (a == 15 || a == 16) && b == 16 {
            return false;
        }
        if b == 4 || b == 8 || b == 7 || a == 5 {
            return false;
        }
        if a == 8 && self.ext_pict(pos) {
            let mut p = pp;
            while p > 0 {
                p = prev_start(s, p);
                if self.gcb(p) != 4 {
                    return !self.ext_pict(p);
                }
            }
            return true;
        }
        if a == 6 && b == 6 {
            let mut n = 0;
            let mut p = pos;
            while p > 0 {
                p = prev_start(s, p);
                if self.gcb(p) != 6 {
                    break;
                }
                n += 1;
            }
            return n % 2 == 0;
        }
        true
    }

    fn anchor(&self, a: Anchor, pos: usize) -> bool {
        let s = self.s;
        let n = s.len();
        match a {
            Anchor::BeginBuf => pos == 0,
            Anchor::BeginLine => pos == 0 || s[pos - 1] == b'\n',
            Anchor::EndBuf => pos == n,
            Anchor::SemiEndBuf => pos == n || (pos + 1 == n && s[pos] == b'\n'),
            Anchor::EndLine => pos == n || s[pos] == b'\n',
            Anchor::BeginPosition => pos == self.search_start,
            Anchor::WordBoundary => self.word_before(pos) != self.word_after(pos),
            Anchor::NoWordBoundary => self.word_before(pos) == self.word_after(pos),
            Anchor::SegBoundary => self.seg_boundary(pos),
            Anchor::NoSegBoundary => !self.seg_boundary(pos),
        }
    }

    // Matches folded `want` against the input at pos; returns the end.
    fn match_ic(&self, want: &[u32], pos: usize) -> Option<usize> {
        let mut p = pos;
        let mut k = 0;
        let mut buf = Vec::new();
        while k < want.len() {
            if p >= self.s.len() {
                return None;
            }
            let (c, l) = char_at(self.s, p);
            buf.clear();
            unicode::push_fold(c, &mut buf);
            for x in buf.iter() {
                if k >= want.len() || want[k] != *x {
                    return None;
                }
                k += 1;
            }
            p += l;
        }
        Some(p)
    }

    fn backref(&self, refs: &[usize], ic: bool, level: Option<i64>, pos: usize) -> Option<usize> {
        if let Some(l) = level {
            if l != 0 {
                return None;
            }
        }
        // Oniguruma tries a duplicated name's groups from the last one.
        let mut i = refs.len();
        while i > 0 {
            i -= 1;
            let g = refs[i];
            if 2 * g + 1 >= self.slots.len() {
                continue;
            }
            let (a, b) = (self.slots[2 * g], self.slots[2 * g + 1]);
            if a < 0 || b < 0 {
                continue;
            }
            let sub = &self.s[a as usize..b as usize];
            if ic {
                let mut want = Vec::new();
                let mut j = 0;
                while j < sub.len() {
                    let (c, l) = char_at(sub, j);
                    unicode::push_fold(c, &mut want);
                    j += l;
                }
                if let Some(e) = self.match_ic(&want, pos) {
                    return Some(e);
                }
            } else if self.s.len() - pos >= sub.len() && &self.s[pos..pos + sub.len()] == sub {
                return Some(pos + sub.len());
            }
        }
        None
    }

    fn any_set(&self, refs: &[usize]) -> bool {
        for g in refs.iter() {
            if 2 * g + 1 < self.slots.len() && self.slots[2 * g] >= 0 && self.slots[2 * g + 1] >= 0 {
                return true;
            }
        }
        false
    }

    fn visit(&mut self, pc: usize, pos: usize) -> bool {
        let i = pc * (self.s.len() + 1) + pos;
        let (w, b) = (i >> 6, 1u64 << (i & 63));
        if self.memo[w] & b != 0 {
            return false;
        }
        if self.memo[w] == 0 {
            self.touched.push(w);
        }
        self.memo[w] |= b;
        true
    }

    fn clear_memo(&mut self) {
        while let Some(w) = self.touched.pop() {
            self.memo[w] = 0;
        }
    }

    /// Runs from `pc` at `pos` until Match (top) or Succeed (sub-program).
    fn run(&mut self, start_pc: usize, start_pos: usize, top: bool, want: Option<usize>) -> Result<Option<usize>, String> {
        let re = self.re;
        let mut stack: Vec<Bt> = Vec::new();
        let mut pc = start_pc;
        let mut pos = start_pos;
        let longest = top && self.re.opts & parse::OPT_FIND_LONGEST != 0;
        let not_empty = top && self.re.opts & parse::OPT_FIND_NOT_EMPTY != 0;
        loop {
            self.steps += 1;
            if self.steps > self.budget {
                return Err("Regex failure: match step limit exceeded".to_string());
            }
            let mut ok = true;
            if top && self.use_memo && !self.visit(pc, pos) {
                ok = false;
            }
            if ok {
                match &re.prog[pc] {
                    Inst::Str(v) => {
                        if self.s.len() - pos >= v.len() && &self.s[pos..pos + v.len()] == &v[..] {
                            pos += v.len();
                            pc += 1;
                        } else {
                            ok = false;
                        }
                    }
                    Inst::StrIc(v) => match self.match_ic(v, pos) {
                        Some(e) => {
                            pos = e;
                            pc += 1;
                        }
                        None => ok = false,
                    },
                    Inst::Class(i) => {
                        if pos < self.s.len() {
                            let (c, l) = char_at(self.s, pos);
                            if self.re.classes[*i].matches(c, l) {
                                pos += l;
                                pc += 1;
                            } else {
                                ok = false;
                            }
                        } else {
                            ok = false;
                        }
                    }
                    Inst::Word(not) => {
                        if pos < self.s.len() {
                            let (c, l) = char_at(self.s, pos);
                            if self.is_word(c) != *not {
                                pos += l;
                                pc += 1;
                            } else {
                                ok = false;
                            }
                        } else {
                            ok = false;
                        }
                    }
                    Inst::Any(ml) => {
                        if pos < self.s.len() && (*ml || self.s[pos] != b'\n') {
                            pos += char_at(self.s, pos).1;
                            pc += 1;
                        } else {
                            ok = false;
                        }
                    }
                    Inst::TrueAny => {
                        if pos < self.s.len() {
                            pos += char_at(self.s, pos).1;
                            pc += 1;
                        } else {
                            ok = false;
                        }
                    }
                    Inst::Anchor(a) => {
                        if self.anchor(*a, pos) {
                            pc += 1;
                        } else {
                            ok = false;
                        }
                    }
                    Inst::Split(a, b) => {
                        stack.push(Bt::Branch(*b, pos));
                        pc = *a;
                    }
                    Inst::Jmp(a) => pc = *a,
                    Inst::Save(i) => {
                        stack.push(Bt::Slot(*i, self.slots[*i]));
                        self.slots[*i] = pos as i64;
                        pc += 1;
                    }
                    Inst::Look(ahead, neg, end, back) => {
                        let (ahead, neg, end, back) = (*ahead, *neg, *end, *back);
                        let saved = self.slots.clone();
                        let saved_regs = self.regs.clone();
                        let found = if ahead { self.run(pc + 1, pos, false, None)?.is_some() } else { self.behind(pc + 1, pos, back)? };
                        if found != neg {
                            if neg {
                                self.slots = saved;
                                self.regs = saved_regs;
                            } else {
                                stack.push(Bt::Slots(saved));
                                stack.push(Bt::Regs(saved_regs));
                            }
                            pc = end;
                        } else {
                            self.slots = saved;
                            self.regs = saved_regs;
                            ok = false;
                        }
                    }
                    Inst::Atomic(end) => {
                        let end = *end;
                        let saved = self.slots.clone();
                        let saved_regs = self.regs.clone();
                        match self.run(pc + 1, pos, false, None)? {
                            Some(e) => {
                                stack.push(Bt::Slots(saved));
                                stack.push(Bt::Regs(saved_regs));
                                pos = e;
                                pc = end;
                            }
                            None => {
                                self.slots = saved;
                                self.regs = saved_regs;
                                ok = false;
                            }
                        }
                    }
                    Inst::CondTry(yes, no) => {
                        let (yes, no) = (*yes, *no);
                        let saved = self.slots.clone();
                        let saved_regs = self.regs.clone();
                        match self.run(pc + 1, pos, false, None)? {
                            Some(e) => {
                                stack.push(Bt::Slots(saved));
                                stack.push(Bt::Regs(saved_regs));
                                pos = e;
                                pc = yes;
                            }
                            None => {
                                self.slots = saved;
                                self.regs = saved_regs;
                                pc = no;
                            }
                        }
                    }
                    Inst::Succeed => {
                        if want.is_none() || want == Some(pos) {
                            return Ok(Some(pos));
                        }
                        ok = false;
                    }
                    Inst::Backref(refs, ic, level) => match self.backref(refs, *ic, *level, pos) {
                        Some(e) => {
                            pos = e;
                            pc += 1;
                        }
                        None => ok = false,
                    },
                    Inst::Checker(refs, no) => {
                        if self.any_set(refs) {
                            pc += 1;
                        } else {
                            pc = *no;
                        }
                    }
                    Inst::Keep => {
                        stack.push(Bt::KeepAt(self.keep));
                        self.keep = pos;
                        pc += 1;
                    }
                    Inst::Fail => ok = false,
                    Inst::Match => {
                        if not_empty && pos == self.keep {
                            ok = false;
                        } else if longest {
                            let better = match &self.best {
                                Some((k, e, _)) => pos - self.keep > e - k,
                                None => true,
                            };
                            if better {
                                self.best = Some((self.keep, pos, self.slots.clone()));
                            }
                            ok = false;
                        } else {
                            return Ok(Some(pos));
                        }
                    }
                    Inst::CntInit(r) => {
                        stack.push(Bt::Reg(*r, self.regs[*r]));
                        self.regs[*r] = 0;
                        pc += 1;
                    }
                    Inst::CntLoop(r, lower, upper, greedy, exit) => {
                        let n = self.regs[*r];
                        if n < *lower {
                            pc += 1;
                        } else if *upper != INF && n >= *upper {
                            pc = *exit;
                        } else if *greedy {
                            stack.push(Bt::Branch(*exit, pos));
                            pc += 1;
                        } else {
                            stack.push(Bt::Branch(pc + 1, pos));
                            pc = *exit;
                        }
                    }
                    Inst::CntInc(r) => {
                        stack.push(Bt::Reg(*r, self.regs[*r]));
                        self.regs[*r] += 1;
                        pc += 1;
                    }
                    Inst::EmptyMark(r) => {
                        stack.push(Bt::Reg(*r, self.regs[*r]));
                        self.regs[*r] = pos as i64;
                        pc += 1;
                    }
                    Inst::EmptyCheck(r, exit) => {
                        // An empty iteration ends the loop, as Oniguruma's empty check does.
                        if self.regs[*r] == pos as i64 {
                            pc = *exit;
                        } else {
                            pc += 1;
                        }
                    }
                }
            }
            if !ok {
                loop {
                    match stack.pop() {
                        None => return Ok(None),
                        Some(Bt::Branch(p, q)) => {
                            pc = p;
                            pos = q;
                            break;
                        }
                        Some(Bt::Slot(i, v)) => self.slots[i] = v,
                        Some(Bt::Reg(i, v)) => self.regs[i] = v,
                        Some(Bt::Slots(v)) => self.slots = v,
                        Some(Bt::Regs(v)) => self.regs = v,
                        Some(Bt::KeepAt(k)) => self.keep = k,
                    }
                }
            }
        }
    }

    // Lookbehind: some start at or before pos whose match ends exactly at pos.
    fn behind(&mut self, pc: usize, pos: usize, back: Option<usize>) -> Result<bool, String> {
        let mut start = pos;
        let mut n = 0usize;
        loop {
            let saved = self.slots.clone();
            if self.run(pc, start, false, Some(pos))?.is_some() {
                return Ok(true);
            }
            self.slots = saved;
            if start == 0 {
                return Ok(false);
            }
            if let Some(b) = back {
                if n >= b {
                    return Ok(false);
                }
            }
            start = prev_start(self.s, start);
            n += 1;
        }
    }

    // One onig_search: the leftmost match at or after `from`.
    fn search(&mut self, from: usize) -> Result<Option<(usize, usize)>, String> {
        self.search_start = from;
        self.best = None;
        let not_empty = self.re.opts & parse::OPT_FIND_NOT_EMPTY != 0;
        let mut start = from;
        loop {
            let mut i = 0;
            while i < self.slots.len() {
                self.slots[i] = -1;
                i += 1;
            }
            self.keep = start;
            if not_empty && self.use_memo {
                self.clear_memo();
            }
            if let Some(e) = self.run(0, start, true, None)? {
                self.clear_memo();
                return Ok(Some((self.keep, e)));
            }
            if start >= self.s.len() {
                break;
            }
            start += char_at(self.s, start).1;
        }
        self.clear_memo();
        match self.best.take() {
            Some((k, e, sl)) => {
                self.slots = sl;
                Ok(Some((k, e)))
            }
            None => Ok(None),
        }
    }
}

// Converts byte offsets to code point offsets, caching the last position.
struct CpIndex<'a> {
    s: &'a [u8],
    byte: usize,
    cp: usize,
}

impl<'a> CpIndex<'a> {
    fn at(&mut self, b: usize) -> usize {
        if b < self.byte {
            self.byte = 0;
            self.cp = 0;
        }
        while self.byte < b {
            if self.s[self.byte] & 0xC0 != 0x80 {
                self.cp += 1;
            }
            self.byte += 1;
        }
        self.cp
    }
}

/// Group count, not counting the whole match.
pub fn groups(re: &Regex) -> usize {
    (re.nslots / 2).saturating_sub(1)
}

/// Group name, for groups numbered from 1.
pub fn group_name(re: &Regex, g: usize) -> Option<&String> {
    match re.names.get(g) {
        Some(Some(n)) => Some(n),
        _ => None,
    }
}

/// Byte spans of the first match, or all when `global`: start, end, then a start and end per group (-1 if unset).
pub fn find_slots(re: &Regex, s: &str, global: bool, out: &mut Vec<i64>) -> Result<(), String> {
    let b = s.as_bytes();
    let cells = re.prog.len().saturating_mul(b.len() + 1);
    let use_memo = re.memo_ok && cells <= MEMO_LIMIT;
    let budget = (b.len() as u64 + 1).saturating_mul(re.prog.len() as u64 + 1).saturating_mul(100).max(MIN_BUDGET);
    let mut vm = Vm {
        re,
        s: b,
        slots: vec![-1; re.nslots],
        regs: vec![0; re.nregs],
        keep: 0,
        search_start: 0,
        steps: 0,
        budget,
        memo: if use_memo { vec![0; cells / 64 + 1] } else { Vec::new() },
        touched: Vec::new(),
        use_memo,
        best: None,
    };
    let ng = groups(re);
    let mut start = 0;
    while start <= b.len() {
        let (ms, me) = match vm.search(start)? {
            Some(m) => m,
            None => break,
        };
        out.push(ms as i64);
        out.push(me as i64);
        let mut g = 1;
        while g <= ng {
            out.push(vm.slots[2 * g]);
            out.push(vm.slots[2 * g + 1]);
            g += 1;
        }
        if !global {
            break;
        }
        // jq resumes at the match end, one char further after an empty match.
        start = if me == ms {
            if me >= b.len() {
                break;
            }
            me + char_at(b, me).1
        } else {
            me
        };
    }
    Ok(())
}

/// Finds the first match, or all matches when `global`, as jq's f_match does.
pub fn find(re: &Regex, s: &str, global: bool) -> Result<Vec<Match>, String> {
    let mut slots = Vec::new();
    find_slots(re, s, global, &mut slots)?;
    let ng = groups(re);
    let mut idx = CpIndex { s: s.as_bytes(), byte: 0, cp: 0 };
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < slots.len() {
        let (ms, me) = (slots[i] as usize, slots[i + 1] as usize);
        let mut caps = Vec::with_capacity(ng);
        let mut g = 1;
        while g <= ng {
            let (cs, ce) = (slots[i + 2 * g], slots[i + 2 * g + 1]);
            let name = re.names[g].clone();
            if cs < 0 || ce < 0 || ce < cs {
                caps.push(Capture { offset: -1, length: 0, string: None, name });
            } else {
                let (cs, ce) = (cs as usize, ce as usize);
                let off = idx.at(cs);
                let end = idx.at(ce);
                caps.push(Capture {
                    offset: off as i64,
                    length: (end - off) as i64,
                    string: Some(s[cs..ce].to_string()),
                    name,
                });
            }
            g += 1;
        }
        let (lo, hi) = if me < ms { (me, ms) } else { (ms, me) };
        let off = idx.at(lo);
        let end = idx.at(hi);
        out.push(Match { offset: off as i64, length: (end - off) as i64, string: s[lo..hi].to_string(), captures: caps });
        i += 2 * (ng + 1);
    }
    Ok(out)
}
