//! jq's own syntax check: its flex scanner and bison LALR tables, run with bison's error recovery,
//! so syntax errors read exactly as jq reports them.

mod cfuncs;
mod tables;

pub use cfuncs::CFUNCS;

use crate::value::Value;
use tables::*;

#[derive(Clone, Copy)]
pub enum Act {
    Fail,
    ModuleMeta,
    ImportPath,
    ObjectKey,
}

/// A parse error at the byte span `start..end`, as jq's `yyerror` receives it.
pub struct SyntaxError {
    pub msg: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Cond {
    Initial,
    Paren,
    Bracket,
    Brace,
    QqInterp,
    QqString,
    Comment,
}

type Loc = (usize, usize);

struct Scanner<'a> {
    b: &'a [u8],
    pos: usize,
    stack: Vec<Cond>,
    lloc: Loc,
}

const KEYWORDS: [(&str, i32); 18] = [
    ("as", AS),
    ("import", IMPORT),
    ("include", INCLUDE),
    ("module", MODULE),
    ("def", DEF),
    ("if", IF),
    ("then", THEN),
    ("else", ELSE),
    ("elif", ELSE_IF),
    ("and", AND),
    ("or", OR),
    ("end", END),
    ("reduce", REDUCE),
    ("foreach", FOREACH),
    ("try", TRY),
    ("catch", CATCH),
    ("label", LABEL),
    ("break", BREAK),
];

const OPS: [(&str, i32); 16] = [
    ("?//", ALTERNATION),
    ("//=", SETDEFINEDOR),
    ("!=", NEQ),
    ("==", EQ),
    ("//", DEFINEDOR),
    ("|=", SETPIPE),
    ("+=", SETPLUS),
    ("-=", SETMINUS),
    ("*=", SETMULT),
    ("/=", SETDIV),
    ("%=", SETMOD),
    ("<=", LESSEQ),
    (">=", GREATEREQ),
    ("..", REC),
    ("$__loc__", LOC),
    ("", 0),
];

fn ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

fn ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

impl<'a> Scanner<'a> {
    fn at(&self, i: usize) -> u8 {
        if i < self.b.len() { self.b[i] } else { 0 }
    }

    fn has(&self, i: usize) -> bool {
        i < self.b.len()
    }

    fn cond(&self) -> Cond {
        match self.stack.last() {
            Some(c) => *c,
            None => Cond::Initial,
        }
    }

    // YY_USER_ACTION: each match, even skipped white space, becomes yylloc.
    fn take(&mut self, n: usize) -> Loc {
        self.lloc = (self.pos, self.pos + n);
        self.pos += n;
        self.lloc
    }

    // `([a-zA-Z_][a-zA-Z_0-9]*::)*[a-zA-Z_][a-zA-Z_0-9]*` from `i`, or 0.
    fn ident_len(&self, i: usize) -> usize {
        if !ident_start(self.at(i)) {
            return 0;
        }
        let mut j = i;
        loop {
            while ident_char(self.at(j)) {
                j += 1;
            }
            if self.at(j) == b':' && self.at(j + 1) == b':' && ident_start(self.at(j + 2)) {
                j += 2;
                continue;
            }
            return j - i;
        }
    }

    // `([0-9]+(\.[0-9]*)?|\.[0-9]+)([eE][+-]?[0-9]+)?` from `i`, or 0.
    fn number_len(&self, i: usize) -> usize {
        let mut j = i;
        if self.at(j).is_ascii_digit() {
            while self.at(j).is_ascii_digit() {
                j += 1;
            }
            if self.at(j) == b'.' {
                j += 1;
                while self.at(j).is_ascii_digit() {
                    j += 1;
                }
            }
        } else if self.at(j) == b'.' && self.at(j + 1).is_ascii_digit() {
            j += 1;
            while self.at(j).is_ascii_digit() {
                j += 1;
            }
        } else {
            return 0;
        }
        if self.at(j) == b'e' || self.at(j) == b'E' {
            let mut k = j + 1;
            if self.at(k) == b'+' || self.at(k) == b'-' {
                k += 1;
            }
            if self.at(k).is_ascii_digit() {
                while self.at(k).is_ascii_digit() {
                    k += 1;
                }
                j = k;
            }
        }
        j - i
    }

    // `(\\[^u(]|\\u[a-zA-Z0-9]{0,4})+` from `i`, or 0.
    fn escape_len(&self, i: usize) -> usize {
        let mut j = i;
        while self.at(j) == b'\\' && self.has(j + 1) {
            let n = self.b[j + 1];
            if n == b'(' {
                break;
            }
            if n == b'u' {
                let mut k = j + 2;
                while k < j + 6 && self.has(k) && self.b[k].is_ascii_alphanumeric() {
                    k += 1;
                }
                j = k;
            } else {
                j += 2;
            }
        }
        j - i
    }

    fn enter(&mut self, c: Cond, tok: i32) -> (i32, Loc, Option<String>) {
        let l = self.take(1);
        self.stack.push(c);
        (tok, l, None)
    }

    fn try_exit(&mut self, c: u8) -> (i32, Loc, Option<String>) {
        let l = self.take(1);
        let (want, ret) = match self.cond() {
            Cond::Paren => (b')', b')' as i32),
            Cond::Bracket => (b']', b']' as i32),
            Cond::Brace => (b'}', b'}' as i32),
            Cond::QqInterp => (b')', QQSTRING_INTERP_END),
            _ => return (INVALID_CHARACTER, l, None),
        };
        if want != c {
            return (INVALID_CHARACTER, l, None);
        }
        self.stack.pop();
        (ret, l, None)
    }

    /// The next token as `yylex` returns it: its code, `yylloc`, and any `FAIL` message for it.
    fn next(&mut self) -> (i32, Loc, Option<String>) {
        loop {
            if !self.has(self.pos) {
                if self.cond() == Cond::Comment {
                    self.stack.pop();
                }
                return (YYEOF, self.lloc, None);
            }
            let p = self.pos;
            let c = self.b[p];
            match self.cond() {
                Cond::Comment => {
                    let n = if c == b'\\' && self.at(p + 1) == b'\\' {
                        2
                    } else if c == b'\\' && self.at(p + 1) == b'\n' {
                        2
                    } else if c == b'\\' && self.at(p + 1) == b'\r' && self.at(p + 2) == b'\n' {
                        3
                    } else if c == b'\n' || (c == b'\r' && self.at(p + 1) == b'\n') {
                        let n = if c == b'\n' { 1 } else { 2 };
                        self.take(n);
                        self.stack.pop();
                        continue;
                    } else {
                        1
                    };
                    self.take(n);
                }
                Cond::QqString => {
                    if c == b'\\' && self.at(p + 1) == b'(' {
                        let l = self.take(2);
                        self.stack.push(Cond::QqInterp);
                        return (QQSTRING_INTERP_START, l, None);
                    }
                    if c == b'"' {
                        let l = self.take(1);
                        self.stack.pop();
                        return (QQSTRING_END, l, None);
                    }
                    let n = self.escape_len(p);
                    if n > 0 {
                        let lit = format!("\"{}\"", String::from_utf8_lossy(&self.b[p..p + n]));
                        let l = self.take(n);
                        let fail = match crate::json::parse_one(&lit) {
                            Ok(_) => None,
                            Err(m) => Some(m),
                        };
                        return (QQSTRING_TEXT, l, fail);
                    }
                    let mut j = p;
                    while self.has(j) && self.b[j] != b'\\' && self.b[j] != b'"' {
                        j += 1;
                    }
                    if j > p {
                        let l = self.take(j - p);
                        return (QQSTRING_TEXT, l, None);
                    }
                    let l = self.take(1);
                    return (INVALID_CHARACTER, l, None);
                }
                _ => {
                    if c == b' ' || c == b'\t' || c == b'\n' || c == b'\r' {
                        let mut j = p;
                        while matches!(self.at(j), b' ' | b'\t' | b'\n' | b'\r') && self.has(j) {
                            j += 1;
                        }
                        self.take(j - p);
                        continue;
                    }
                    if c == b'#' {
                        self.take(1);
                        self.stack.push(Cond::Comment);
                        continue;
                    }
                    return self.token(p, c);
                }
            }
        }
    }

    fn token(&mut self, p: usize, c: u8) -> (i32, Loc, Option<String>) {
        match c {
            b'[' => return self.enter(Cond::Bracket, b'[' as i32),
            b'{' => return self.enter(Cond::Brace, b'{' as i32),
            b'(' => return self.enter(Cond::Paren, b'(' as i32),
            b']' | b'}' | b')' => return self.try_exit(c),
            b'"' => return self.enter(Cond::QqString, QQSTRING_START),
            _ => {}
        }
        // Longest match wins; on a tie, the rule listed first in lexer.l.
        let mut best = (0usize, INVALID_CHARACTER);
        for (op, tok) in OPS.iter() {
            let ob = op.as_bytes();
            if !ob.is_empty() && self.b.len() - p >= ob.len() && &self.b[p..p + ob.len()] == ob && ob.len() > best.0 {
                best = (ob.len(), *tok);
            }
        }
        if b".?=;,:|+-*/%$<>".contains(&c) && best.0 < 1 {
            best = (1, c as i32);
        }
        if c == b'@' {
            let mut j = p + 1;
            while ident_char(self.at(j)) && self.has(j) {
                j += 1;
            }
            if j - p > best.0 && j > p + 1 {
                best = (j - p, FORMAT);
            }
        }
        let n = self.number_len(p);
        if n > best.0 {
            best = (n, LITERAL);
        }
        let n = self.ident_len(p);
        if n > best.0 {
            best = (n, IDENT);
            for (kw, tok) in KEYWORDS.iter() {
                if kw.as_bytes() == &self.b[p..p + n] {
                    best = (n, *tok);
                }
            }
        }
        if c == b'.' {
            let n = self.ident_len(p + 1);
            let mut k = 0;
            while k < n && ident_char(self.b[p + 1 + k]) {
                k += 1;
            }
            if k > 0 && k + 1 > best.0 {
                best = (k + 1, FIELD);
            }
        }
        if c == b'$' {
            let n = self.ident_len(p + 1);
            if n > 0 && n + 1 > best.0 {
                best = (n + 1, BINDING);
            }
        }
        if best.0 == 0 {
            best = (1, INVALID_CHARACTER);
        }
        let l = self.take(best.0);
        (best.1, l, None)
    }
}

fn symbol(tok: i32) -> usize {
    if tok <= YYEOF {
        return 0;
    }
    if tok <= YYMAXUTOK { YYTRANSLATE[tok as usize] as usize } else { 2 }
}

fn table_is_error(n: i32) -> bool {
    n == YYTABLE_NINF
}

// yytnamerr: a quoted name loses its quotes unless it holds an apostrophe, a comma or a backslash.
fn tname(sym: usize) -> String {
    let s = YYTNAME[sym];
    let b = s.as_bytes();
    if b.first() == Some(&b'"') {
        let mut out = String::new();
        let mut i = 1;
        while i < b.len() {
            match b[i] {
                b'\'' | b',' => return s.to_string(),
                b'\\' => {
                    if b.get(i + 1) != Some(&b'\\') {
                        return s.to_string();
                    }
                    out.push('\\');
                    i += 1;
                }
                b'"' => return out,
                ch => out.push(ch as char),
            }
            i += 1;
        }
    }
    s.to_string()
}

// yysyntax_error with parse.error verbose: up to four expected tokens, else none.
fn syntax_message(state: usize, token: Option<usize>) -> String {
    let tok = match token {
        Some(t) => t,
        None => return "syntax error".to_string(),
    };
    let mut expected = Vec::new();
    let n = YYPACT[state] as i32;
    if n != YYPACT_NINF {
        let begin = if n < 0 { -n } else { 0 };
        let lim = YYLAST - n + 1;
        let end = if lim < YYNTOKENS { lim } else { YYNTOKENS };
        let mut x = begin;
        while x < end {
            let i = (x + n) as usize;
            if YYCHECK[i] as i32 == x && x != 1 && !table_is_error(YYTABLE[i] as i32) {
                if expected.len() == 4 {
                    expected.clear();
                    break;
                }
                expected.push(x as usize);
            }
            x += 1;
        }
    }
    let mut msg = format!("syntax error, unexpected {}", tname(tok));
    let mut k = 0;
    while k < expected.len() {
        msg.push_str(if k == 0 { ", expecting " } else { " or " });
        msg.push_str(&tname(expected[k]));
        k += 1;
    }
    msg
}

const YYINITDEPTH: usize = 200;
const YYMAXDEPTH: usize = 10000;

struct Run<'a> {
    src: &'a str,
    errors: Vec<SyntaxError>,
}

impl<'a> Run<'a> {
    fn fail(&mut self, msg: String, l: Loc) {
        self.errors.push(SyntaxError { msg, start: l.0, end: l.1 });
    }

    // The value of the source in `l` if jq builds it as one constant.
    fn constant(&self, l: Loc) -> Option<Value> {
        let text = self.src.get(l.0..l.1)?;
        let m = crate::parser::parse_program_with(text, true).ok()?;
        if m.meta.is_some() || !m.imports.is_empty() || !m.defs.is_empty() {
            return None;
        }
        crate::parser::jq_const(m.body.as_ref()?, self.src, l.0, "<top-level>")
    }

    fn action(&mut self, rule: usize, locs: &[Loc], whole: Loc) {
        let mut k = 0;
        while k < ACTIONS.len() {
            let (r, act, off, msg) = ACTIONS[k];
            k += 1;
            if r as usize != rule {
                continue;
            }
            let at = if off == 1 { whole } else { locs[(locs.len() as isize - 1 + off as isize) as usize] };
            match act {
                Act::Fail => self.fail(msg.to_string(), at),
                Act::ModuleMeta => match self.constant(at) {
                    None => self.fail("Module metadata must be constant".to_string(), at),
                    Some(Value::Obj(_)) => {}
                    Some(_) => self.fail("Module metadata must be an object".to_string(), at),
                },
                Act::ImportPath => {
                    if self.constant(at).is_none() {
                        self.fail("Import path must be constant".to_string(), at);
                    }
                }
                Act::ObjectKey => match self.constant(at) {
                    Some(Value::Str(_) | Value::Tiny(..)) | None => {}
                    Some(v) => self.fail(
                        format!("Cannot use {} ({}) as object key", v.type_name(), crate::builtins::trunc(&v)),
                        at,
                    ),
                },
            }
        }
    }
}

/// Runs jq's parser over `src` and returns the errors jq would report while parsing it.
pub fn check(src: &str) -> Vec<SyntaxError> {
    let mut sc = Scanner { b: src.as_bytes(), pos: 0, stack: Vec::new(), lloc: (0, 0) };
    let mut run = Run { src, errors: Vec::new() };
    let mut states: Vec<usize> = vec![0];
    let mut locs: Vec<Loc> = vec![(0, 0)];
    let mut stacksize = YYINITDEPTH;
    let mut yychar: Option<i32> = None;
    let mut yylloc: Loc = (0, 0);
    let mut errstatus = 0;
    let mut range1: Loc;
    let mut state = 0usize;
    // Bison's labels, as a state machine.
    enum L {
        NewState,
        Backup,
        Default,
        Reduce(usize),
        ErrLab,
        ErrLab1,
    }
    let mut at = L::NewState;
    range1 = (0, 0);
    loop {
        match at {
            L::NewState => {
                if states.len() >= stacksize {
                    if stacksize >= YYMAXDEPTH {
                        run.fail("memory exhausted".to_string(), yylloc);
                        return run.errors;
                    }
                    stacksize = (stacksize * 2).min(YYMAXDEPTH);
                }
                if state == YYFINAL as usize {
                    return run.errors;
                }
                at = L::Backup;
            }
            L::Backup => {
                let mut n = YYPACT[state] as i32;
                if n == YYPACT_NINF {
                    at = L::Default;
                    continue;
                }
                if yychar.is_none() {
                    let (t, l, fail) = sc.next();
                    yylloc = l;
                    if let Some(m) = fail {
                        run.fail(m, l);
                    }
                    yychar = Some(t);
                }
                let tok = symbol(yychar.unwrap_or(YYEOF));
                n += tok as i32;
                if n < 0 || n > YYLAST || YYCHECK[n as usize] as usize != tok {
                    at = L::Default;
                    continue;
                }
                let v = YYTABLE[n as usize] as i32;
                if v <= 0 {
                    if table_is_error(v) {
                        at = L::ErrLab;
                    } else {
                        at = L::Reduce((-v) as usize);
                    }
                    continue;
                }
                if errstatus > 0 {
                    errstatus -= 1;
                }
                state = v as usize;
                states.push(state);
                locs.push(yylloc);
                yychar = None;
                at = L::NewState;
            }
            L::Default => {
                let r = YYDEFACT[state] as usize;
                at = if r == 0 { L::ErrLab } else { L::Reduce(r) };
            }
            L::Reduce(rule) => {
                let len = YYR2[rule] as usize;
                let top = locs.len();
                let whole = if len > 0 { (locs[top - len].0, locs[top - 1].1) } else { (locs[top - 1].1, locs[top - 1].1) };
                range1 = whole;
                run.action(rule, &locs, whole);
                states.truncate(states.len() - len);
                locs.truncate(locs.len() - len);
                locs.push(whole);
                let lhs = YYR1[rule] as i32 - YYNTOKENS;
                let below = states[states.len() - 1];
                let i = YYPGOTO[lhs as usize] as i32 + below as i32;
                state = if i >= 0 && i <= YYLAST && YYCHECK[i as usize] as usize == below {
                    YYTABLE[i as usize] as usize
                } else {
                    YYDEFGOTO[lhs as usize] as usize
                };
                states.push(state);
                at = L::NewState;
            }
            L::ErrLab => {
                let token = yychar.map(symbol);
                if errstatus == 0 {
                    run.fail(syntax_message(state, token), yylloc);
                }
                range1 = yylloc;
                if errstatus == 3 {
                    match yychar {
                        Some(t) if t <= YYEOF => return run.errors,
                        Some(_) => yychar = None,
                        None => {}
                    }
                }
                at = L::ErrLab1;
            }
            L::ErrLab1 => {
                errstatus = 3;
                let next;
                loop {
                    let mut n = YYPACT[state] as i32;
                    if n != YYPACT_NINF {
                        n += 1;
                        if n >= 0 && n <= YYLAST && YYCHECK[n as usize] == 1 {
                            let v = YYTABLE[n as usize] as i32;
                            if v > 0 {
                                next = v as usize;
                                break;
                            }
                        }
                    }
                    if states.len() == 1 {
                        return run.errors;
                    }
                    range1 = locs[locs.len() - 1];
                    states.pop();
                    locs.pop();
                    state = states[states.len() - 1];
                }
                locs.push((range1.0, yylloc.1));
                state = next;
                states.push(state);
                at = L::NewState;
            }
        }
    }
}
