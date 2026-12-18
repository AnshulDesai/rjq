//! Tokens of the jq language, as jq's lexer.l defines them.

use crate::json;
use crate::value::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    Field(String),
    Binding(String),
    Keyword(&'static str),
    Num(String),
    Format(String),
    Str(Vec<Part>),
    Op(&'static str),
    Loc,
    /// A character jq's lexer rejects, or a closing bracket with no opener.
    Invalid,
    Eof,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    Interp(Vec<Token>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub pos: usize,
    pub end: usize,
}

pub const KEYWORDS: [&str; 20] = [
    "as", "import", "include", "module", "def", "if", "then", "else", "elif", "and", "or", "end", "reduce", "foreach",
    "try", "catch", "label", "break", "__loc__", "not_a_keyword",
];

const OPS: [&str; 32] = [
    "?//", "//=", "|=", "+=", "-=", "*=", "/=", "%=", "<=", ">=", "!=", "==", "..", "//", ".", "?", "=", ";",
    ",", ":", "|", "+", "-", "*", "/", "%", "$", "<", ">", "[", "{", "(",
];

pub struct LexError {
    pub msg: String,
    pub pos: usize,
    pub len: usize,
}

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

pub fn lex(src: &str) -> Result<Vec<Token>, LexError> {
    lex_with(src, false)
}

/// With `lenient`, an invalid escape adds nothing to its string, as in the program jq builds after
/// reporting it.
pub fn lex_with(src: &str, lenient: bool) -> Result<Vec<Token>, LexError> {
    let b = src.as_bytes();
    let mut pos = 0;
    let (toks, end) = lex_until(b, &mut pos, false, lenient)?;
    let _ = end;
    Ok(toks)
}

/// Lexes until EOF, or in an interpolation until its closing `)`.
fn lex_until(b: &[u8], pos: &mut usize, interp: bool, lenient: bool) -> Result<(Vec<Token>, usize), LexError> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    loop {
        skip_space(b, pos);
        let start = *pos;
        if *pos >= b.len() {
            if interp {
                return Err(LexError { msg: "unterminated string interpolation".to_string(), pos: start, len: 1 });
            }
            out.push(Token { tok: Tok::Eof, pos: start, end: start });
            return Ok((out, start));
        }
        let c = b[*pos];
        if c == b'"' {
            *pos += 1;
            let parts = lex_string(b, pos, lenient)?;
            out.push(Token { tok: Tok::Str(parts), pos: start, end: *pos });
            continue;
        }
        if c == b'@' && *pos + 1 < b.len() && is_ident(b[*pos + 1]) {
            *pos += 1;
            let s = *pos;
            while *pos < b.len() && is_ident(b[*pos]) {
                *pos += 1;
            }
            out.push(Token { tok: Tok::Format(text(b, s, *pos)), pos: start, end: *pos });
            continue;
        }
        if c.is_ascii_digit() || (c == b'.' && *pos + 1 < b.len() && b[*pos + 1].is_ascii_digit()) {
            out.push(Token { tok: Tok::Num(lex_number(b, pos)), pos: start, end: *pos });
            continue;
        }
        if c == b'.' && *pos + 1 < b.len() && is_ident_start(b[*pos + 1]) {
            *pos += 1;
            let s = *pos;
            while *pos < b.len() && is_ident(b[*pos]) {
                *pos += 1;
            }
            out.push(Token { tok: Tok::Field(text(b, s, *pos)), pos: start, end: *pos });
            continue;
        }
        if c == b'$' && *pos + 1 < b.len() && is_ident_start(b[*pos + 1]) {
            *pos += 1;
            let name = lex_qualified(b, pos);
            let tok = if name == "__loc__" { Tok::Loc } else { Tok::Binding(name) };
            out.push(Token { tok, pos: start, end: *pos });
            continue;
        }
        if is_ident_start(c) {
            let name = lex_qualified(b, pos);
            let tok = match keyword(&name) {
                Some(k) => Tok::Keyword(k),
                None => Tok::Ident(name),
            };
            out.push(Token { tok, pos: start, end: *pos });
            continue;
        }
        if c == b')' || c == b']' || c == b'}' {
            if interp && c == b')' && depth == 0 {
                *pos += 1;
                return Ok((out, start));
            }
            *pos += 1;
            if depth == 0 {
                out.push(Token { tok: Tok::Invalid, pos: start, end: *pos });
                continue;
            }
            depth -= 1;
            out.push(Token { tok: Tok::Op(match c { b')' => ")", b']' => "]", _ => "}" }), pos: start, end: *pos });
            continue;
        }
        let mut matched = None;
        for op in OPS.iter() {
            let ob = op.as_bytes();
            if b.len() - *pos >= ob.len() && &b[*pos..*pos + ob.len()] == ob {
                matched = Some(*op);
                break;
            }
        }
        match matched {
            Some(op) => {
                *pos += op.len();
                if op == "(" || op == "[" || op == "{" {
                    depth += 1;
                }
                out.push(Token { tok: Tok::Op(op), pos: start, end: *pos });
            }
            None => {
                let len = std::str::from_utf8(&b[start..]).ok().and_then(|t| t.chars().next()).map(|ch| ch.len_utf8()).unwrap_or(1);
                *pos += len;
                out.push(Token { tok: Tok::Invalid, pos: start, end: *pos });
            }
        }
    }
}

fn keyword(name: &str) -> Option<&'static str> {
    for k in KEYWORDS.iter() {
        if *k == name && *k != "__loc__" && *k != "not_a_keyword" {
            return Some(k);
        }
    }
    None
}

fn text(b: &[u8], s: usize, e: usize) -> String {
    String::from_utf8_lossy(&b[s..e]).into_owned()
}

fn lex_qualified(b: &[u8], pos: &mut usize) -> String {
    let s = *pos;
    loop {
        while *pos < b.len() && is_ident(b[*pos]) {
            *pos += 1;
        }
        if *pos + 2 < b.len() && b[*pos] == b':' && b[*pos + 1] == b':' && is_ident_start(b[*pos + 2]) {
            *pos += 2;
            continue;
        }
        break;
    }
    text(b, s, *pos)
}

fn lex_number(b: &[u8], pos: &mut usize) -> String {
    let s = *pos;
    while *pos < b.len() && b[*pos].is_ascii_digit() {
        *pos += 1;
    }
    if *pos < b.len() && b[*pos] == b'.' {
        *pos += 1;
        while *pos < b.len() && b[*pos].is_ascii_digit() {
            *pos += 1;
        }
    }
    if *pos < b.len() && (b[*pos] == b'e' || b[*pos] == b'E') {
        let mut q = *pos + 1;
        if q < b.len() && (b[q] == b'+' || b[q] == b'-') {
            q += 1;
        }
        if q < b.len() && b[q].is_ascii_digit() {
            while q < b.len() && b[q].is_ascii_digit() {
                q += 1;
            }
            *pos = q;
        }
    }
    text(b, s, *pos)
}

fn skip_space(b: &[u8], pos: &mut usize) {
    while *pos < b.len() {
        let c = b[*pos];
        if c == b' ' || c == b'\t' || c == b'\n' || c == b'\r' {
            *pos += 1;
        } else if c == b'#' {
            // A backslash before a newline continues the comment (jq 1.7.1).
            while *pos < b.len() && b[*pos] != b'\n' {
                if b[*pos] == b'\\' && *pos + 1 < b.len() {
                    if b[*pos + 1] == b'\n' {
                        *pos += 2;
                        continue;
                    }
                    if b[*pos + 1] == b'\r' && *pos + 2 < b.len() && b[*pos + 2] == b'\n' {
                        *pos += 3;
                        continue;
                    }
                    if b[*pos + 1] == b'\\' {
                        *pos += 2;
                        continue;
                    }
                }
                *pos += 1;
            }
        } else {
            break;
        }
    }
}

fn lex_string(b: &[u8], pos: &mut usize, lenient: bool) -> Result<Vec<Part>, LexError> {
    let mut parts = Vec::new();
    let mut text: Vec<u8> = Vec::new();
    let start = *pos;
    loop {
        if *pos >= b.len() {
            return Err(LexError { msg: "unterminated string literal".to_string(), pos: start, len: 1 });
        }
        let c = b[*pos];
        if c == b'"' {
            *pos += 1;
            break;
        }
        if c == b'\\' && *pos + 1 < b.len() && b[*pos + 1] == b'(' {
            if !text.is_empty() {
                parts.push(Part::Text(json::utf8_lossy(std::mem::take(&mut text))));
            }
            *pos += 2;
            let (toks, end) = lex_until(b, pos, true, lenient)?;
            let mut toks = toks;
            toks.push(Token { tok: Tok::Eof, pos: end, end });
            parts.push(Part::Interp(toks));
            continue;
        }
        if c == b'\\' {
            let run_start = *pos;
            let run = escape_run(b, pos);
            // Like jq, hand each run of escapes to the JSON parser as a string literal.
            let lit = format!("\"{}\"", String::from_utf8_lossy(run));
            match json::parse_one(&lit) {
                Ok(crate::value::Value::Str(s)) => text.extend_from_slice(s.as_bytes()),
                Ok(_) => {}
                Err(_) if lenient => {}
                Err(m) => return Err(LexError { msg: m, pos: run_start, len: run.len() }),
            }
            continue;
        }
        text.push(c);
        *pos += 1;
    }
    if !text.is_empty() || parts.is_empty() {
        parts.push(Part::Text(json::utf8_lossy(text)));
    }
    Ok(parts)
}

/// The longest run matching jq's `(\\[^u(]|\\u[a-zA-Z0-9]{0,4})+`.
fn escape_run<'a>(b: &'a [u8], pos: &mut usize) -> &'a [u8] {
    let s = *pos;
    while *pos < b.len() && b[*pos] == b'\\' {
        if *pos + 1 >= b.len() {
            *pos += 1;
            break;
        }
        let n = b[*pos + 1];
        if n == b'(' {
            break;
        }
        if n == b'u' {
            let mut k = *pos + 2;
            while k < b.len() && k < *pos + 6 && b[k].is_ascii_alphanumeric() {
                k += 1;
            }
            *pos = k;
        } else {
            *pos += 2;
        }
    }
    &b[s..*pos]
}

/// Parses a number literal the way jq's lexer passes it to the JSON parser.
pub fn number_literal(s: &str) -> Value {
    match crate::num::scan_number(s.as_bytes(), false) {
        Some(n) => json::token_value(n),
        None => Value::Num(s.parse::<f64>().unwrap_or(0.0)),
    }
}
