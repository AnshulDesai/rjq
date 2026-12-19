//! Recursive-descent parser for jq's grammar (parser.y), with the same precedences.

use crate::ast::*;
use crate::lexer::{self, Part, Tok, Token};
use crate::value::{Map, Value};

pub struct ParseError {
    pub msg: String,
    pub pos: usize,
    pub len: usize,
}

pub struct Parser<'a> {
    toks: &'a [Token],
    i: usize,
    src: &'a str,
}

type R<T> = Result<T, ParseError>;

fn describe(t: &Tok) -> String {
    match t {
        Tok::Ident(s) => format!("IDENT \"{}\"", s),
        Tok::Field(s) => format!("FIELD \".{}\"", s),
        Tok::Binding(s) => format!("BINDING \"${}\"", s),
        Tok::Keyword(k) => k.to_string(),
        Tok::Num(_) => "LITERAL".to_string(),
        Tok::Format(f) => format!("FORMAT \"@{}\"", f),
        Tok::Str(_) => "QQSTRING_START".to_string(),
        Tok::Op(o) => format!("'{}'", o),
        Tok::Loc => "\"$__loc__\"".to_string(),
        Tok::Invalid => "INVALID_CHARACTER".to_string(),
        Tok::Eof => "end of file".to_string(),
    }
}

pub fn parse_program(src: &str) -> R<Module> {
    parse_program_with(src, false)
}

/// `parse_program`, with the lexer's `lenient` escapes.
pub fn parse_program_with(src: &str, lenient: bool) -> R<Module> {
    let toks = match lexer::lex_with(src, lenient) {
        Ok(t) => t,
        Err(e) => return Err(ParseError { msg: e.msg, pos: e.pos, len: e.len }),
    };
    let mut p = Parser { toks: &toks, i: 0, src };
    let m = p.module(true)?;
    if !p.at_eof() {
        return Err(p.unexpected_expecting("end of file"));
    }
    Ok(m)
}

/// A library file: imports and definitions only.
pub fn parse_library(src: &str) -> R<Module> {
    let toks = match lexer::lex(src) {
        Ok(t) => t,
        Err(e) => return Err(ParseError { msg: e.msg, pos: e.pos, len: e.len }),
    };
    let mut p = Parser { toks: &toks, i: 0, src };
    let m = p.module(false)?;
    if !p.at_eof() {
        return Err(p.unexpected());
    }
    Ok(m)
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &Tok {
        &self.toks[self.i].tok
    }

    fn peek_at(&self, n: usize) -> &Tok {
        let j = (self.i + n).min(self.toks.len() - 1);
        &self.toks[j].tok
    }

    fn pos(&self) -> usize {
        self.toks[self.i].pos
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek(), Tok::Eof)
    }

    fn bump(&mut self) -> Tok {
        let t = self.toks[self.i].tok.clone();
        if self.i + 1 < self.toks.len() {
            self.i += 1;
        }
        t
    }

    fn is_op(&self, op: &str) -> bool {
        matches!(self.peek(), Tok::Op(o) if *o == op)
    }

    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Tok::Keyword(k) if *k == kw)
    }

    fn unexpected(&self) -> ParseError {
        ParseError { msg: format!("syntax error, unexpected {}", describe(self.peek())), pos: self.err_pos(), len: self.err_len() }
    }

    fn unexpected_expecting(&self, what: &str) -> ParseError {
        ParseError { msg: format!("syntax error, unexpected {}, expecting {}", describe(self.peek()), what), pos: self.err_pos(), len: self.err_len() }
    }

    fn err_len(&self) -> usize {
        let t = if self.at_eof() && self.i > 0 { &self.toks[self.i - 1] } else { &self.toks[self.i] };
        (t.end - t.pos).max(1)
    }

    /// End of the last token consumed.
    fn prev_end(&self) -> usize {
        if self.i > 0 { self.toks[self.i - 1].end } else { 0 }
    }

    /// Bison places an unexpected end of file at the last real token.
    fn err_pos(&self) -> usize {
        if self.at_eof() && self.i > 0 {
            return self.toks[self.i - 1].pos;
        }
        self.pos()
    }

    fn expect_op(&mut self, op: &str) -> R<()> {
        if self.is_op(op) {
            self.bump();
            Ok(())
        } else {
            Err(self.unexpected())
        }
    }

    fn expect_kw(&mut self, kw: &str) -> R<()> {
        if self.is_kw(kw) {
            self.bump();
            Ok(())
        } else {
            Err(self.unexpected())
        }
    }

    fn module(&mut self, main: bool) -> R<Module> {
        let mut meta = None;
        if self.is_kw("module") {
            self.bump();
            meta = Some(self.metadata()?);
            self.expect_op(";")?;
        }
        let mut imports = Vec::new();
        while self.is_kw("import") || self.is_kw("include") {
            imports.push(self.import()?);
        }
        let mut defs = Vec::new();
        while self.is_kw("def") {
            defs.push(self.funcdef()?);
        }
        if main && !self.at_eof() && !starts_term(self.peek()) {
            return Err(self.unexpected_expecting("end of file"));
        }
        let body = if main && !self.at_eof() { Some(self.query()?) } else { None };
        Ok(Module { meta, imports, defs, body })
    }

    fn import(&mut self) -> R<Import> {
        let include = self.is_kw("include");
        self.bump();
        let at = self.pos();
        let path = match self.peek().clone() {
            Tok::Str(parts) => match const_string(&parts) {
                Some(p) => p,
                None => {
                    let len = self.toks[self.i].end - at;
                    return Err(ParseError { msg: "Import path must be constant".to_string(), pos: at, len });
                }
            },
            _ => return Err(self.unexpected()),
        };
        self.bump();
        let mut alias = None;
        let mut is_data = false;
        if !include {
            self.expect_kw("as")?;
            match self.bump() {
                Tok::Ident(n) => alias = Some(n),
                Tok::Binding(n) => {
                    alias = Some(n);
                    is_data = true;
                }
                _ => return Err(self.unexpected()),
            }
        }
        let mut meta = None;
        if !self.is_op(";") {
            meta = Some(self.metadata()?);
        }
        self.expect_op(";")?;
        Ok(Import { path, alias, is_data, meta })
    }

    fn metadata(&mut self) -> R<Value> {
        let at = self.pos();
        let m = self.postfix_term()?;
        let len = self.prev_end() - at;
        let v = match jq_const(&m, self.src, 0, "<top-level>") {
            Some(v) => v,
            None => return Err(ParseError { msg: "Module metadata must be constant".to_string(), pos: at, len }),
        };
        if !matches!(v, Value::Obj(_)) {
            return Err(ParseError { msg: "Module metadata must be an object".to_string(), pos: at, len });
        }
        Ok(v)
    }

    fn funcdef(&mut self) -> R<FuncDef> {
        self.expect_kw("def")?;
        let name = match self.bump() {
            Tok::Ident(n) => n,
            Tok::Keyword(k) => k.to_string(),
            _ => return Err(self.unexpected()),
        };
        let mut params = Vec::new();
        if self.is_op("(") {
            self.bump();
            loop {
                match self.bump() {
                    Tok::Ident(n) => params.push(Param::Filter(n)),
                    Tok::Binding(n) => params.push(Param::Value(n)),
                    _ => return Err(self.unexpected()),
                }
                if self.is_op(";") {
                    self.bump();
                    continue;
                }
                self.expect_op(")")?;
                break;
            }
        }
        self.expect_op(":")?;
        let body = self.query()?;
        self.expect_op(";")?;
        Ok(FuncDef { name, params, body })
    }

    pub fn query(&mut self) -> R<Ast> {
        if self.is_kw("def") {
            let mut defs = Vec::new();
            while self.is_kw("def") {
                defs.push(self.funcdef()?);
            }
            let body = self.query()?;
            return Ok(Ast::Defs(defs, Box::new(body)));
        }
        if self.is_kw("label") {
            self.bump();
            let name = match self.bump() {
                Tok::Binding(n) => n,
                _ => return Err(self.unexpected()),
            };
            self.expect_op("|")?;
            let body = self.query()?;
            return Ok(Ast::Label(name, Box::new(body)));
        }
        let lhs = self.comma()?;
        if self.is_op("|") {
            self.bump();
            let rhs = self.query()?;
            return Ok(Ast::Pipe(Box::new(lhs), Box::new(rhs)));
        }
        Ok(lhs)
    }

    fn comma(&mut self) -> R<Ast> {
        let mut lhs = self.pipe_operand()?;
        while self.is_op(",") {
            self.bump();
            let rhs = self.pipe_operand()?;
            lhs = Ast::Comma(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    /// An `Expr`, or `Expr as Patterns | Query`, which takes the rest of the query.
    fn pipe_operand(&mut self) -> R<Ast> {
        if self.is_kw("def") || self.is_kw("label") {
            return self.query();
        }
        let e = self.expr(0)?;
        if self.is_kw("as") {
            self.bump();
            let pats = self.patterns()?;
            self.expect_op("|")?;
            let body = self.query()?;
            return Ok(Ast::Bind(Box::new(e), pats, Box::new(body)));
        }
        Ok(e)
    }

    fn patterns(&mut self) -> R<Vec<Pattern>> {
        let mut pats = vec![self.pattern()?];
        while self.is_op("?//") {
            self.bump();
            pats.push(self.pattern()?);
        }
        Ok(pats)
    }

    fn pattern(&mut self) -> R<Pattern> {
        match self.peek().clone() {
            Tok::Binding(n) => {
                self.bump();
                Ok(Pattern::Var(n))
            }
            Tok::Op("[") => {
                self.bump();
                let mut items = Vec::new();
                loop {
                    items.push(self.pattern()?);
                    if self.is_op(",") {
                        self.bump();
                        continue;
                    }
                    self.expect_op("]")?;
                    break;
                }
                Ok(Pattern::Array(items))
            }
            Tok::Op("{") => {
                self.bump();
                let mut entries = Vec::new();
                loop {
                    entries.push(self.obj_pattern()?);
                    if self.is_op(",") {
                        self.bump();
                        continue;
                    }
                    self.expect_op("}")?;
                    break;
                }
                Ok(Pattern::Object(entries))
            }
            _ => Err(self.unexpected_expecting("BINDING or '[' or '{'")),
        }
    }

    fn obj_pattern(&mut self) -> R<(Ast, Option<String>, Option<Pattern>)> {
        match self.peek().clone() {
            Tok::Binding(n) => {
                self.bump();
                let key = Ast::Literal(Value::str(&n));
                if self.is_op(":") {
                    self.bump();
                    let p = self.pattern()?;
                    return Ok((key, Some(n), Some(p)));
                }
                Ok((key, Some(n), None))
            }
            Tok::Ident(n) => {
                self.bump();
                self.expect_op(":")?;
                Ok((Ast::Literal(Value::str(&n)), None, Some(self.pattern()?)))
            }
            Tok::Keyword(k) => {
                self.bump();
                self.expect_op(":")?;
                Ok((Ast::Literal(Value::str(k)), None, Some(self.pattern()?)))
            }
            Tok::Str(_) | Tok::Format(_) => {
                let key = self.string_term()?;
                self.expect_op(":")?;
                Ok((key, None, Some(self.pattern()?)))
            }
            Tok::Op("(") => {
                self.bump();
                let at = self.pos();
                let key = self.query()?;
                self.expect_op(")")?;
                self.expect_op(":")?;
                Ok((Ast::Pos(at, Box::new(key)), None, Some(self.pattern()?)))
            }
            _ => Err(self.unexpected()),
        }
    }

    fn binop_info(&self) -> Option<(u8, Assoc, &'static str)> {
        let o = match self.peek() {
            Tok::Op(o) => *o,
            Tok::Keyword("and") => "and",
            Tok::Keyword("or") => "or",
            _ => return None,
        };
        let (prec, assoc) = match o {
            "//" => (1, Assoc::Right),
            "=" | "|=" | "+=" | "-=" | "*=" | "/=" | "%=" | "//=" => (2, Assoc::Non),
            "or" => (3, Assoc::Left),
            "and" => (4, Assoc::Left),
            "==" | "!=" | "<" | "<=" | ">" | ">=" => (5, Assoc::Non),
            "+" | "-" => (6, Assoc::Left),
            "*" | "/" | "%" => (7, Assoc::Left),
            _ => return None,
        };
        Some((prec, assoc, o))
    }

    /// Binary operators at or above `min`, by precedence climbing.
    fn expr(&mut self, min: u8) -> R<Ast> {
        let mut lhs = self.postfix_term()?;
        let mut last_non: Option<u8> = None;
        loop {
            let (prec, assoc, op) = match self.binop_info() {
                Some(x) => x,
                None => break,
            };
            if prec < min {
                break;
            }
            if assoc == Assoc::Non && last_non == Some(prec) {
                return Err(self.unexpected());
            }
            self.bump();
            let next_min = if assoc == Assoc::Right { prec } else { prec + 1 };
            let rhs = self.expr(next_min)?;
            lhs = make_binop(op, lhs, rhs);
            last_non = if assoc == Assoc::Non { Some(prec) } else { None };
        }
        Ok(lhs)
    }

    fn postfix_term(&mut self) -> R<Ast> {
        let mut t = self.primary()?;
        loop {
            match self.peek().clone() {
                Tok::Field(f) => {
                    self.bump();
                    t = Ast::Index(Box::new(t), Box::new(Ast::Literal(Value::str(&f))));
                    t = self.opt(t);
                }
                Tok::Op(".") => match self.peek_at(1).clone() {
                    Tok::Str(_) => {
                        self.bump();
                        let k = self.string_term()?;
                        t = Ast::Index(Box::new(t), Box::new(k));
                        t = self.opt(t);
                    }
                    Tok::Op("[") => {
                        self.bump();
                        t = self.bracket(t)?;
                    }
                    _ => return Err(self.unexpected()),
                },
                Tok::Op("[") => {
                    t = self.bracket(t)?;
                }
                Tok::Op("?") => {
                    self.bump();
                    t = Ast::Try(Box::new(t), None);
                }
                _ => break,
            }
        }
        Ok(t)
    }

    fn opt(&mut self, t: Ast) -> Ast {
        if self.is_op("?") {
            self.bump();
            Ast::Opt(Box::new(t))
        } else {
            t
        }
    }

    fn bracket(&mut self, t: Ast) -> R<Ast> {
        self.expect_op("[")?;
        if self.is_op("]") {
            self.bump();
            let e = Ast::Each(Box::new(t));
            return Ok(self.opt(e));
        }
        if self.is_op(":") {
            self.bump();
            let hi = self.query()?;
            self.expect_op("]")?;
            let s = Ast::Slice(Box::new(t), None, Some(Box::new(hi)));
            return Ok(self.opt(s));
        }
        let q = self.query()?;
        if self.is_op(":") {
            self.bump();
            let hi = if self.is_op("]") { None } else { Some(Box::new(self.query()?)) };
            self.expect_op("]")?;
            let s = Ast::Slice(Box::new(t), Some(Box::new(q)), hi);
            return Ok(self.opt(s));
        }
        self.expect_op("]")?;
        let e = Ast::Index(Box::new(t), Box::new(q));
        Ok(self.opt(e))
    }

    fn string_term(&mut self) -> R<Ast> {
        let fmt = if let Tok::Format(f) = self.peek().clone() {
            self.bump();
            f
        } else {
            "text".to_string()
        };
        match self.bump() {
            Tok::Str(parts) => self.string_parts(fmt, &parts),
            _ => Err(self.unexpected()),
        }
    }

    fn string_parts(&mut self, fmt: String, parts: &[Part]) -> R<Ast> {
        let mut out = Vec::new();
        for p in parts {
            match p {
                Part::Text(s) => out.push(StrPart::Text(s.clone())),
                Part::Interp(toks) => {
                    let mut sub = Parser { toks, i: 0, src: self.src };
                    let q = sub.query()?;
                    if !sub.at_eof() {
                        return Err(sub.unexpected_expecting("QQSTRING_INTERP_END or '|' or ','"));
                    }
                    out.push(StrPart::Interp(q));
                }
            }
        }
        if out.len() == 1 {
            if let StrPart::Text(s) = &out[0] {
                return Ok(Ast::Literal(Value::str(s)));
            }
        }
        if out.is_empty() {
            return Ok(Ast::Literal(Value::str("")));
        }
        Ok(Ast::Str(fmt, out))
    }

    fn primary(&mut self) -> R<Ast> {
        let pos = self.pos();
        match self.peek().clone() {
            Tok::Op(".") => {
                self.bump();
                if let Tok::Str(_) = self.peek() {
                    let k = self.string_term()?;
                    let t = Ast::Index(Box::new(Ast::Identity), Box::new(k));
                    return Ok(self.opt(t));
                }
                Ok(Ast::Identity)
            }
            Tok::Op("..") => {
                self.bump();
                Ok(Ast::Recurse)
            }
            Tok::Field(f) => {
                self.bump();
                let t = Ast::Index(Box::new(Ast::Identity), Box::new(Ast::Literal(Value::str(&f))));
                Ok(self.opt(t))
            }
            Tok::Num(n) => {
                self.bump();
                Ok(Ast::Literal(lexer::number_literal(&n)))
            }
            Tok::Str(_) => self.string_term(),
            Tok::Format(f) => {
                if let Tok::Str(_) = self.peek_at(1) {
                    return self.string_term();
                }
                self.bump();
                Ok(Ast::Format(f))
            }
            Tok::Op("-") => {
                self.bump();
                let t = self.postfix_term()?;
                Ok(Ast::Neg(Box::new(t)))
            }
            Tok::Op("(") => {
                self.bump();
                let q = self.query()?;
                self.expect_op(")")?;
                Ok(q)
            }
            Tok::Op("[") => {
                self.bump();
                if self.is_op("]") {
                    self.bump();
                    return Ok(Ast::Array(None));
                }
                let q = self.query()?;
                self.expect_op("]")?;
                Ok(Ast::Array(Some(Box::new(q))))
            }
            Tok::Op("{") => {
                self.bump();
                self.object()
            }
            Tok::Op("$") => {
                // `$$$$name` from builtin.jq.
                if self.is_seq(&["$", "$", "$"]) {
                    self.bump();
                    self.bump();
                    self.bump();
                    if let Tok::Binding(n) = self.bump() {
                        return Ok(Ast::VarTake(n));
                    }
                }
                Err(self.unexpected())
            }
            Tok::Binding(n) => {
                self.bump();
                Ok(Ast::Pos(pos, Box::new(Ast::Var(n))))
            }
            Tok::Loc => {
                self.bump();
                Ok(Ast::Loc(pos))
            }
            Tok::Keyword("reduce") => {
                self.bump();
                let src = self.expr(0)?;
                self.expect_kw("as")?;
                let pats = self.patterns()?;
                self.expect_op("(")?;
                let init = self.query()?;
                self.expect_op(";")?;
                let upd = self.query()?;
                self.expect_op(")")?;
                Ok(Ast::Reduce(Box::new(src), pats, Box::new(init), Box::new(upd)))
            }
            Tok::Keyword("foreach") => {
                self.bump();
                let src = self.expr(0)?;
                self.expect_kw("as")?;
                let pats = self.patterns()?;
                self.expect_op("(")?;
                let init = self.query()?;
                self.expect_op(";")?;
                let upd = self.query()?;
                let mut ext = None;
                if self.is_op(";") {
                    self.bump();
                    ext = Some(Box::new(self.query()?));
                }
                self.expect_op(")")?;
                Ok(Ast::Foreach(Box::new(src), pats, Box::new(init), Box::new(upd), ext))
            }
            Tok::Keyword("if") => {
                self.bump();
                self.if_rest()
            }
            Tok::Keyword("try") => {
                self.bump();
                let body = self.postfix_term()?;
                let mut handler = None;
                if self.is_kw("catch") {
                    self.bump();
                    handler = Some(Box::new(self.postfix_term()?));
                }
                Ok(Ast::Try(Box::new(body), handler))
            }
            Tok::Keyword("break") => {
                self.bump();
                match self.bump() {
                    Tok::Binding(n) => Ok(Ast::Located(pos, self.prev_end() - pos, Box::new(Ast::Break(n)))),
                    _ => Err(ParseError { msg: "break requires a label to break to".to_string(), pos, len: 5 }),
                }
            }
            Tok::Ident(name) => {
                self.bump();
                match name.as_str() {
                    "true" if !self.is_op("(") => return Ok(Ast::Literal(Value::True)),
                    "false" if !self.is_op("(") => return Ok(Ast::Literal(Value::False)),
                    "null" if !self.is_op("(") => return Ok(Ast::Literal(Value::Null)),
                    _ => {}
                }
                let mut args = Vec::new();
                if self.is_op("(") {
                    self.bump();
                    loop {
                        args.push(self.query()?);
                        if self.is_op(";") {
                            self.bump();
                            continue;
                        }
                        self.expect_op(")")?;
                        break;
                    }
                }
                Ok(Ast::Call(name, args, pos))
            }
            _ => Err(self.unexpected()),
        }
    }

    fn is_seq(&self, ops: &[&str]) -> bool {
        let mut k = 0;
        while k < ops.len() {
            match self.peek_at(k) {
                Tok::Op(o) if *o == ops[k] => {}
                _ => return false,
            }
            k += 1;
        }
        matches!(self.peek_at(k), Tok::Binding(_))
    }

    fn if_rest(&mut self) -> R<Ast> {
        let cond = self.query()?;
        self.expect_kw("then")?;
        let then = self.query()?;
        let els = if self.is_kw("elif") {
            self.bump();
            Some(Box::new(self.if_rest()?))
        } else if self.is_kw("else") {
            self.bump();
            let e = self.query()?;
            self.expect_kw("end")?;
            Some(Box::new(e))
        } else {
            self.expect_kw("end")?;
            None
        };
        Ok(Ast::If(Box::new(cond), Box::new(then), els))
    }

    fn object(&mut self) -> R<Ast> {
        let mut pairs = Vec::new();
        if self.is_op("}") {
            self.bump();
            return Ok(Ast::Object(pairs));
        }
        loop {
            let pos = self.pos();
            let (key, default): (Ast, Option<Ast>) = match self.peek().clone() {
                Tok::Ident(n) => {
                    self.bump();
                    (Ast::Literal(Value::str(&n)), Some(field(&n)))
                }
                Tok::Keyword(k) => {
                    self.bump();
                    (Ast::Literal(Value::str(k)), Some(field(k)))
                }
                Tok::Binding(n) => {
                    self.bump();
                    if self.is_op(":") {
                        (Ast::Var(n), None)
                    } else {
                        (Ast::Literal(Value::str(&n)), Some(Ast::Pos(pos, Box::new(Ast::Var(n)))))
                    }
                }
                Tok::Loc => {
                    self.bump();
                    (Ast::Literal(Value::str("__loc__")), Some(Ast::Loc(pos)))
                }
                Tok::Num(n) => {
                    self.bump();
                    if !self.is_op(":") {
                        let mut j = self.i;
                        let mut end = self.toks[j - 1].end;
                        while j < self.toks.len() && !matches!(self.toks[j].tok, Tok::Op(":") | Tok::Op(",") | Tok::Op("}") | Tok::Eof) {
                            end = self.toks[j].end;
                            j += 1;
                        }
                        return Err(ParseError { msg: "May need parentheses around object key expression".to_string(), pos, len: end - pos });
                    }
                    (Ast::Pos(pos, Box::new(Ast::Literal(lexer::number_literal(&n)))), None)
                }
                Tok::Str(_) | Tok::Format(_) => {
                    let k = self.string_term()?;
                    let d = Ast::Index(Box::new(Ast::Identity), Box::new(k.clone()));
                    (k, Some(d))
                }
                Tok::Op("(") => {
                    self.bump();
                    let at = self.pos();
                    let k = self.query()?;
                    self.expect_op(")")?;
                    (Ast::Pos(at, Box::new(k)), None)
                }
                _ => return Err(self.unexpected()),
            };
            let value = if self.is_op(":") {
                self.bump();
                self.object_value()?
            } else {
                match default {
                    Some(d) => d,
                    None => return Err(self.unexpected()),
                }
            };
            // jq places `$x: v` at the whole pair.
            let key = match key {
                Ast::Var(n) => Ast::Located(pos, self.prev_end() - pos, Box::new(Ast::Var(n))),
                k => k,
            };
            pairs.push((key, value));
            if self.is_op(",") {
                self.bump();
                if self.is_op("}") {
                    self.bump();
                    break;
                }
                continue;
            }
            self.expect_op("}")?;
            break;
        }
        Ok(Ast::Object(pairs))
    }

    fn object_value(&mut self) -> R<Ast> {
        let mut v = self.expr(0)?;
        while self.is_op("|") {
            self.bump();
            let rhs = self.expr(0)?;
            v = Ast::Pipe(Box::new(v), Box::new(rhs));
        }
        Ok(v)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Assoc {
    Left,
    Right,
    Non,
}

fn field(name: &str) -> Ast {
    Ast::Index(Box::new(Ast::Identity), Box::new(Ast::Literal(Value::str(name))))
}

fn make_binop(op: &str, l: Ast, r: Ast) -> Ast {
    let (l, r) = (Box::new(l), Box::new(r));
    match op {
        "//" => Ast::Alt(l, r),
        "and" => Ast::And(l, r),
        "or" => Ast::Or(l, r),
        "=" => Ast::Call("_assign".to_string(), vec![*l, *r], 0),
        "|=" => Ast::Call("_modify".to_string(), vec![*l, *r], 0),
        "+=" => Ast::Update(Some(Op::Add), l, r),
        "-=" => Ast::Update(Some(Op::Sub), l, r),
        "*=" => Ast::Update(Some(Op::Mul), l, r),
        "/=" => Ast::Update(Some(Op::Div), l, r),
        "%=" => Ast::Update(Some(Op::Mod), l, r),
        "//=" => Ast::Update(None, l, r),
        _ => Ast::Binop(
            match op {
                "+" => Op::Add,
                "-" => Op::Sub,
                "*" => Op::Mul,
                "/" => Op::Div,
                "%" => Op::Mod,
                "==" => Op::Eq,
                "!=" => Op::Ne,
                "<" => Op::Lt,
                "<=" => Op::Le,
                ">" => Op::Gt,
                _ => Op::Ge,
            },
            l,
            r,
        ),
    }
}

fn const_string(parts: &[Part]) -> Option<String> {
    let mut s = String::new();
    for p in parts {
        match p {
            Part::Text(t) => s.push_str(t),
            Part::Interp(_) => return None,
        }
    }
    Some(s)
}

/// The value of a constant expression, for module metadata.
pub fn constant(a: &Ast) -> Option<Value> {
    match a {
        Ast::Pos(_, inner) => constant(inner),
        Ast::Literal(v) => Some(v.clone()),
        // Folded as _negate runs, so `-0` on a literal stays 0 as in jq.
        Ast::Neg(x) => match constant(x)? {
            Value::Num(n) => Some(Value::Num(-n)),
            Value::Lit(n) => Some(crate::json::number_value(crate::num::negate(&n))),
            Value::Short(s, _, x) => Some(Value::short_negated(x, s)),
            _ => None,
        },
        Ast::Array(None) => Some(Value::arr(Vec::new())),
        Ast::Array(Some(q)) => {
            let mut items = Vec::new();
            collect_const(q, &mut items)?;
            Some(Value::arr(items))
        }
        Ast::Object(pairs) => {
            let mut m = Map::new();
            for (k, v) in pairs {
                let key = match constant(k)? {
                    Value::Str(s) => s,
                    _ => return None,
                };
                m.insert(key, constant(v)?);
            }
            Some(Value::obj(m))
        }
        _ => None,
    }
}

/// The value of an expression jq builds as one constant (`block_is_const`), such as `1+1` but not `-1`.
/// `base` is where its source starts in `src`, for `$__loc__`'s line.
pub fn jq_const(a: &Ast, src: &str, base: usize, file: &str) -> Option<Value> {
    match a {
        Ast::Pos(_, inner) => jq_const(inner, src, base, file),
        Ast::Literal(v) => Some(v.clone()),
        Ast::Str(_, parts) => {
            let mut s = String::new();
            for p in parts {
                match p {
                    StrPart::Text(t) => s.push_str(t),
                    StrPart::Interp(_) => return None,
                }
            }
            Some(Value::str(&s))
        }
        Ast::Loc(pos) => {
            let end = (base + *pos).min(src.len());
            let line = src.as_bytes()[..end].iter().filter(|b| **b == b'\n').count() + 1;
            let mut m = Map::new();
            m.insert(std::rc::Rc::new("file".to_string()), Value::str(file));
            m.insert(std::rc::Rc::new("line".to_string()), Value::Num(line as f64));
            Some(Value::obj(m))
        }
        Ast::Binop(op, l, r) => crate::builtins::fold_binop(
            crate::compile::op_name(op),
            &jq_const(l, src, base, file)?,
            &jq_const(r, src, base, file)?,
        ),
        Ast::Array(None) => Some(Value::arr(Vec::new())),
        Ast::Array(Some(q)) => {
            let mut items = Vec::new();
            let mut parts = vec![&**q];
            while let Some(x) = parts.pop() {
                match x {
                    Ast::Comma(l, r) => {
                        parts.push(r);
                        parts.push(l);
                    }
                    _ => items.push(jq_const(x, src, base, file)?),
                }
            }
            Some(Value::arr(items))
        }
        Ast::Object(pairs) => {
            let mut m = Map::new();
            for (k, v) in pairs {
                let key = match jq_const(k, src, base, file)? {
                    Value::Str(s) => s,
                    _ => return None,
                };
                m.insert(key, jq_const(v, src, base, file)?);
            }
            Some(Value::obj(m))
        }
        _ => None,
    }
}

fn collect_const(a: &Ast, out: &mut Vec<Value>) -> Option<()> {
    match a {
        Ast::Comma(l, r) => {
            collect_const(l, out)?;
            collect_const(r, out)
        }
        _ => {
            out.push(constant(a)?);
            Some(())
        }
    }
}

/// Whether a token can begin a query, so a stray one is reported as jq does.
fn starts_term(t: &Tok) -> bool {
    match t {
        Tok::Ident(_) | Tok::Field(_) | Tok::Binding(_) | Tok::Num(_) | Tok::Format(_) | Tok::Str(_) | Tok::Loc => true,
        Tok::Keyword(k) => matches!(*k, "reduce" | "foreach" | "if" | "try" | "label" | "def" | "break"),
        Tok::Op(o) => matches!(*o, "." | ".." | "-" | "(" | "[" | "{" | "$"),
        Tok::Eof | Tok::Invalid => false,
    }
}
