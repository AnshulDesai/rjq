use crate::value::Value;

#[derive(Clone, Debug)]
pub enum Ast {
    Identity,
    Recurse,
    Literal(Value),
    /// A string with interpolations, under a format such as `text` or `base64`.
    Str(String, Vec<StrPart>),
    Format(String),
    Index(Box<Ast>, Box<Ast>),
    Slice(Box<Ast>, Option<Box<Ast>>, Option<Box<Ast>>),
    Each(Box<Ast>),
    /// A postfix `?` on an index, slice or iteration: only that op is optional.
    Opt(Box<Ast>),
    /// `try body catch handler`; `?` and plain `try` have no handler.
    Try(Box<Ast>, Option<Box<Ast>>),
    Neg(Box<Ast>),
    Array(Option<Box<Ast>>),
    Object(Vec<(Ast, Ast)>),
    Reduce(Box<Ast>, Vec<Pattern>, Box<Ast>, Box<Ast>),
    Foreach(Box<Ast>, Vec<Pattern>, Box<Ast>, Box<Ast>, Option<Box<Ast>>),
    If(Box<Ast>, Box<Ast>, Option<Box<Ast>>),
    Call(String, Vec<Ast>, usize),
    Var(String),
    /// `$$$$x` from builtin.jq: load and clear the variable.
    VarTake(String),
    Loc(usize),
    Pipe(Box<Ast>, Box<Ast>),
    Comma(Box<Ast>, Box<Ast>),
    Bind(Box<Ast>, Vec<Pattern>, Box<Ast>),
    Label(String, Box<Ast>),
    Break(String),
    Defs(Vec<FuncDef>, Box<Ast>),
    Binop(Op, Box<Ast>, Box<Ast>),
    And(Box<Ast>, Box<Ast>),
    Or(Box<Ast>, Box<Ast>),
    Alt(Box<Ast>, Box<Ast>),
    /// `lhs op= rhs`: the operator, or `None` for `//=`.
    Update(Option<Op>, Box<Ast>, Box<Ast>),
    /// Marks where the inner expression starts, for error messages.
    Pos(usize, Box<Ast>),
    /// Like `Pos`, with the length jq underlines when the inner term is in error.
    Located(usize, usize, Box<Ast>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug)]
pub enum StrPart {
    Text(String),
    Interp(Ast),
}

#[derive(Clone, Debug)]
pub enum Pattern {
    Var(String),
    Array(Vec<Pattern>),
    /// Key expression, an optional `$name` bound to the value, and a sub-pattern.
    Object(Vec<(Ast, Option<String>, Option<Pattern>)>),
}

#[derive(Clone, Debug)]
pub struct FuncDef {
    pub name: String,
    pub params: Vec<Param>,
    pub body: Ast,
}

#[derive(Clone, Debug)]
pub enum Param {
    Filter(String),
    Value(String),
}

#[derive(Clone, Debug)]
pub struct Import {
    pub path: String,
    pub alias: Option<String>,
    pub is_data: bool,
    pub meta: Option<Value>,
}

#[derive(Clone, Debug)]
pub struct Module {
    pub meta: Option<Value>,
    pub imports: Vec<Import>,
    pub defs: Vec<FuncDef>,
    pub body: Option<Ast>,
}

impl Pattern {
    pub fn vars(&self, out: &mut Vec<String>) {
        match self {
            Pattern::Var(v) => {
                if !out.contains(v) {
                    out.push(v.clone());
                }
            }
            Pattern::Array(ps) => {
                for p in ps {
                    p.vars(out);
                }
            }
            Pattern::Object(entries) => {
                for (_, name, sub) in entries {
                    if let Some(n) = name {
                        if !out.contains(n) {
                            out.push(n.clone());
                        }
                    }
                    if let Some(p) = sub {
                        p.vars(out);
                    }
                }
            }
        }
    }
}
