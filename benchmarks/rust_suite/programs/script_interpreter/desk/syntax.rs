use super::{Val, S};

type Parse<T> = Result<T, ()>;
const KEYWORDS:&str="let const function return if else while do for of in break continue switch case default throw try catch finally typeof void delete true false null undefined this";
const OPS: &[&str] = &[
    "...", "===", "!==", "**=", "<<=", ">>=", "?.", "??", "||", "&&", "==", "!=", "<=", ">=", "<<",
    ">>", "**", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=",
];

#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Name,
    Number,
    Text,
    Symbol,
    End,
}
struct Token {
    kind: Kind,
    text: String,
}
fn ident(c: u8) -> bool {
    c.is_ascii_alphabetic() || matches!(c, b'_' | b'$')
}
fn scan(source: &str) -> Parse<Vec<Token>> {
    if !source.is_ascii() {
        return Err(());
    }
    let bytes = source.as_bytes();
    let mut pos = 0;
    let mut output = Vec::new();
    while pos < bytes.len() {
        let start = pos;
        let c = bytes[pos];
        pos += 1;
        if c.is_ascii_whitespace() {
            continue;
        }
        if source[start..].starts_with("//") {
            while pos < bytes.len() && !matches!(bytes[pos], b'\n' | b'\r') {
                pos += 1
            }
            continue;
        }
        if source[start..].starts_with("/*") {
            let off = source[start + 2..].find("*/").ok_or(())?;
            pos = start + 4 + off;
            continue;
        }
        let kind = if ident(c) {
            while pos < bytes.len() && (ident(bytes[pos]) || bytes[pos].is_ascii_digit()) {
                pos += 1
            }
            Kind::Name
        } else if c.is_ascii_digit() {
            if c == b'0' && matches!(bytes.get(pos), Some(b'x' | b'X')) {
                pos += 1;
                let digits = pos;
                while pos < bytes.len() && bytes[pos].is_ascii_hexdigit() {
                    pos += 1
                }
                if pos == digits {
                    return Err(());
                }
            } else {
                while pos < bytes.len() && bytes[pos].is_ascii_digit() {
                    pos += 1
                }
            }
            if pos < bytes.len() && ident(bytes[pos]) {
                return Err(());
            }
            Kind::Number
        } else if c == b'\'' || c == b'"' {
            let mut text = String::new();
            loop {
                let b = *bytes.get(pos).ok_or(())?;
                pos += 1;
                if b == c {
                    break;
                }
                if matches!(b, b'\r' | b'\n') {
                    return Err(());
                }
                if b != b'\\' {
                    text.push(b as char);
                    continue;
                }
                let code = *bytes.get(pos).ok_or(())?;
                pos += 1;
                text.push(match code {
                    b'n' => '\n',
                    b'r' => '\r',
                    b't' => '\t',
                    b'b' => '\x08',
                    b'f' => '\x0c',
                    b'x' => {
                        let pair = source.get(pos..pos + 2).ok_or(())?;
                        if !pair.bytes().all(|c| c.is_ascii_hexdigit()) {
                            return Err(());
                        }
                        let n = u8::from_str_radix(pair, 16).map_err(|_| ())?;
                        if n > 127 {
                            return Err(());
                        }
                        pos += 2;
                        n as char
                    }
                    b'\'' | b'"' | b'/' | b'\\' => code as char,
                    _ => return Err(()),
                });
            }
            output.push(Token {
                kind: Kind::Text,
                text,
            });
            continue;
        } else {
            if !b"=+-*/%&|^<>!~?:.,;()[]{}".contains(&c) {
                return Err(());
            }
            if let Some(op) = OPS.iter().find(|o| source[start..].starts_with(**o)) {
                pos = start + op.len()
            }
            Kind::Symbol
        };
        output.push(Token {
            kind,
            text: source[start..pos].to_string(),
        })
    }
    output.push(Token {
        kind: Kind::End,
        text: String::new(),
    });
    Ok(output)
}

pub(super) enum Expr {
    Literal(Val),
    Name(S),
    This,
    Function(usize),
    Array(Vec<Expr>),
    Object(Vec<(Option<Expr>, Expr)>),
    Spread(Box<Expr>),
    Prop(Box<Expr>, Box<Expr>, bool),
    Call(Box<Expr>, Vec<Expr>),
    Unary(S, Box<Expr>),
    Update(Box<Expr>, i64, bool),
    Binary(S, Box<Expr>, Box<Expr>),
    Assign(S, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
}
impl Expr {
    fn target(&self) -> bool {
        matches!(self, Self::Name(_) | Self::Prop(_, _, false))
    }
}
pub(super) type Block = Vec<Stmt>;
pub(super) enum Stmt {
    Empty,
    Group(Block),
    Expr(Expr),
    Bind(S, bool, Option<Expr>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    While(Expr, Box<Stmt>, bool),
    For(Box<Stmt>, Option<Expr>, Option<Expr>, Box<Stmt>),
    Each(S, bool, bool, Expr, Box<Stmt>),
    Switch(Expr, Vec<(Option<Expr>, Block)>),
    Try(Block, Option<(S, Block)>, Option<Block>),
    Break,
    Continue,
    Return(Option<Expr>),
    Throw(Expr),
}
pub(super) struct Function {
    pub args: Vec<S>,
    pub body: Block,
}
pub(super) struct Program {
    pub body: Block,
    pub functions: Vec<Function>,
}

fn precedence(op: &str) -> u8 {
    match op {
        "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "**=" | "&=" | "|=" | "^=" | "<<=" | ">>=" => 1,
        "?" => 2,
        "??" => 3,
        "||" => 4,
        "&&" => 5,
        "|" => 6,
        "^" => 7,
        "&" => 8,
        "==" | "!=" | "===" | "!==" => 9,
        "<" | "<=" | ">" | ">=" | "in" => 10,
        "<<" | ">>" => 11,
        "+" | "-" => 12,
        "*" | "/" | "%" => 13,
        "**" => 14,
        _ => 0,
    }
}
fn integer(s: &str) -> Parse<i64> {
    if s.starts_with("0x") || s.starts_with("0X") {
        i64::from_str_radix(&s[2..], 16).map_err(|_| ())
    } else {
        s.parse().map_err(|_| ())
    }
}
struct Parser {
    tokens: Vec<Token>,
    i: usize,
    functions: Vec<Function>,
}
impl Parser {
    fn token(&self) -> &Token {
        &self.tokens[self.i]
    }
    fn peek(&self) -> &str {
        let t = self.token();
        if matches!(t.kind, Kind::Name | Kind::Symbol) {
            &t.text
        } else {
            ""
        }
    }
    fn next(&mut self) -> S {
        let text = S::from(self.token().text.as_str());
        if self.token().kind != Kind::End {
            self.i += 1;
        }
        text
    }
    fn take(&mut self, s: &str) -> bool {
        if self.peek() == s {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn must(&mut self, s: &str) -> Parse<()> {
        if self.take(s) {
            Ok(())
        } else {
            Err(())
        }
    }
    fn name(&mut self) -> Parse<S> {
        if self.token().kind != Kind::Name || KEYWORDS.split_whitespace().any(|k| k == self.peek())
        {
            return Err(());
        }
        Ok(self.next())
    }
    fn expression(&mut self) -> Parse<Expr> {
        self.binary(1)
    }
    fn binary(&mut self, min: u8) -> Parse<Expr> {
        let mut lhs = self.prefix()?;
        loop {
            let prec = precedence(self.peek());
            if prec < min {
                break;
            }
            let op = self.next();
            lhs = if prec == 1 {
                if !lhs.target() {
                    return Err(());
                }
                Expr::Assign(op, Box::new(lhs), Box::new(self.expression()?))
            } else if prec == 2 {
                let yes = self.expression()?;
                self.must(":")?;
                Expr::Ternary(Box::new(lhs), Box::new(yes), Box::new(self.expression()?))
            } else {
                let rhs = self.binary(if prec == 14 { prec } else { prec + 1 })?;
                Expr::Binary(op, Box::new(lhs), Box::new(rhs))
            };
        }
        Ok(lhs)
    }
    fn prefix(&mut self) -> Parse<Expr> {
        if matches!(
            self.peek(),
            "!" | "~" | "+" | "-" | "typeof" | "void" | "delete" | "++" | "--"
        ) {
            let op = self.next();
            let rhs = self.prefix()?;
            if matches!(&*op, "++" | "--") {
                if !rhs.target() {
                    return Err(());
                }
                return Ok(Expr::Update(
                    Box::new(rhs),
                    if &*op == "++" { 1 } else { -1 },
                    true,
                ));
            }
            if &*op == "delete" && matches!(rhs, Expr::Prop(_, _, true)) {
                return Err(());
            }
            return Ok(Expr::Unary(op, Box::new(rhs)));
        }
        let mut expr = self.primary()?;
        loop {
            if self.take("(") {
                expr = Expr::Call(Box::new(expr), self.arguments(")")?);
            } else if matches!(self.peek(), "." | "[" | "?.") {
                let optional = self.take("?.");
                let key = if self.take("[") {
                    let key = self.expression()?;
                    self.must("]")?;
                    key
                } else {
                    if !optional {
                        self.must(".")?
                    }
                    if self.token().kind != Kind::Name {
                        return Err(());
                    }
                    Expr::Literal(Val::Str(self.next()))
                };
                expr = Expr::Prop(Box::new(expr), Box::new(key), optional)
            } else {
                break;
            }
        }
        if matches!(self.peek(), "++" | "--") {
            if !expr.target() {
                return Err(());
            }
            let delta = if &*self.next() == "++" { 1 } else { -1 };
            expr = Expr::Update(Box::new(expr), delta, false)
        }
        Ok(expr)
    }
    fn arguments(&mut self, close: &str) -> Parse<Vec<Expr>> {
        let mut values = Vec::new();
        while !self.take(close) {
            values.push(if self.take("...") {
                Expr::Spread(Box::new(self.expression()?))
            } else {
                self.expression()?
            });
            if self.take(close) {
                break;
            }
            self.must(",")?;
        }
        Ok(values)
    }
    fn object(&mut self) -> Parse<Expr> {
        let mut entries = Vec::new();
        while !self.take("}") {
            let key = if self.take("...") {
                None
            } else {
                let key = if self.take("[") {
                    let key = self.expression()?;
                    self.must("]")?;
                    key
                } else {
                    let key = match self.token().kind {
                        Kind::Name | Kind::Text => self.next(),
                        Kind::Number => integer(&self.next())?.to_string().into(),
                        _ => return Err(()),
                    };
                    Expr::Literal(Val::Str(key))
                };
                self.must(":")?;
                Some(key)
            };
            entries.push((key, self.expression()?));
            if self.take("}") {
                break;
            }
            self.must(",")?;
        }
        Ok(Expr::Object(entries))
    }
    fn primary(&mut self) -> Parse<Expr> {
        match self.peek() {
            "(" => {
                self.i += 1;
                let expr = self.expression()?;
                self.must(")")?;
                return Ok(expr);
            }
            "[" => {
                self.i += 1;
                return Ok(Expr::Array(self.arguments("]")?));
            }
            "{" => {
                self.i += 1;
                return self.object();
            }
            "this" => {
                self.i += 1;
                return Ok(Expr::This);
            }
            "function" => {
                self.i += 1;
                return self.function();
            }
            _ => {}
        }
        let value = match self.token().kind {
            Kind::Text => Val::Str(self.next()),
            Kind::Number => Val::Num(integer(&self.next())?),
            Kind::Name => {
                let v = match self.peek() {
                    "undefined" => Val::Undef,
                    "null" => Val::Null,
                    "true" => Val::Bool(true),
                    "false" => Val::Bool(false),
                    _ => return Ok(Expr::Name(self.name()?)),
                };
                self.i += 1;
                v
            }
            _ => return Err(()),
        };
        Ok(Expr::Literal(value))
    }
    fn function(&mut self) -> Parse<Expr> {
        self.must("(")?;
        let mut args = Vec::new();
        if !self.take(")") {
            loop {
                let name = self.name()?;
                if args.contains(&name) {
                    return Err(());
                }
                args.push(name);
                if self.take(")") {
                    break;
                }
                self.must(",")?;
            }
        }
        let body = self.block()?;
        let index = self.functions.len();
        self.functions.push(Function { args, body });
        Ok(Expr::Function(index))
    }
    fn block(&mut self) -> Parse<Block> {
        self.must("{")?;
        let mut body = Vec::new();
        while !self.take("}") {
            body.push(self.statement()?)
        }
        Ok(body)
    }
    fn condition(&mut self) -> Parse<Expr> {
        self.must("(")?;
        let expr = self.expression()?;
        self.must(")")?;
        Ok(expr)
    }
    fn declaration(&mut self, id: S, constant: bool) -> Parse<Stmt> {
        let expr = if self.take("=") {
            Some(self.expression()?)
        } else if constant {
            return Err(());
        } else {
            None
        };
        self.must(";")?;
        Ok(Stmt::Bind(id, constant, expr))
    }
    fn for_loop(&mut self) -> Parse<Stmt> {
        self.must("(")?;
        let init = if self.take(";") {
            Stmt::Empty
        } else if matches!(self.peek(), "let" | "const") {
            let constant = &*self.next() == "const";
            let id = self.name()?;
            if matches!(self.peek(), "in" | "of") {
                let keys = &*self.next() == "in";
                let iterable = self.expression()?;
                self.must(")")?;
                return Ok(Stmt::Each(
                    id,
                    constant,
                    keys,
                    iterable,
                    Box::new(self.statement()?),
                ));
            }
            self.declaration(id, constant)?
        } else {
            let expr = self.expression()?;
            self.must(";")?;
            Stmt::Expr(expr)
        };
        let test = if self.take(";") {
            None
        } else {
            let x = self.expression()?;
            self.must(";")?;
            Some(x)
        };
        let step = if self.take(")") {
            None
        } else {
            let x = self.expression()?;
            self.must(")")?;
            Some(x)
        };
        Ok(Stmt::For(
            Box::new(init),
            test,
            step,
            Box::new(self.statement()?),
        ))
    }
    fn switch(&mut self) -> Parse<Stmt> {
        let expr = self.condition()?;
        self.must("{")?;
        let mut cases = Vec::new();
        let mut default = false;
        while !self.take("}") {
            let condition = if self.take("case") {
                Some(self.expression()?)
            } else if self.take("default") && !default {
                default = true;
                None
            } else {
                return Err(());
            };
            self.must(":")?;
            let mut body = Vec::new();
            while !matches!(self.peek(), "case" | "default" | "}") {
                body.push(self.statement()?)
            }
            cases.push((condition, body));
        }
        Ok(Stmt::Switch(expr, cases))
    }
    fn statement(&mut self) -> Parse<Stmt> {
        if self.take(";") {
            return Ok(Stmt::Empty);
        }
        if self.peek() == "{" {
            return Ok(Stmt::Group(self.block()?));
        }
        if matches!(self.peek(), "let" | "const") {
            let constant = &*self.next() == "const";
            let id = self.name()?;
            return self.declaration(id, constant);
        }
        if self.take("function") {
            let id = self.name()?;
            return Ok(Stmt::Bind(id, false, Some(self.function()?)));
        }
        if self.take("if") {
            let condition = self.condition()?;
            let yes = Box::new(self.statement()?);
            let no = if self.take("else") {
                Some(Box::new(self.statement()?))
            } else {
                None
            };
            return Ok(Stmt::If(condition, yes, no));
        }
        if self.take("while") {
            return Ok(Stmt::While(
                self.condition()?,
                Box::new(self.statement()?),
                false,
            ));
        }
        if self.take("do") {
            let body = Box::new(self.statement()?);
            self.must("while")?;
            let cond = self.condition()?;
            self.must(";")?;
            return Ok(Stmt::While(cond, body, true));
        }
        if self.take("for") {
            return self.for_loop();
        }
        if self.take("switch") {
            return self.switch();
        }
        if self.take("try") {
            let body = self.block()?;
            let catch = if self.take("catch") {
                self.must("(")?;
                let id = self.name()?;
                self.must(")")?;
                Some((id, self.block()?))
            } else {
                None
            };
            let finally = if self.take("finally") {
                Some(self.block()?)
            } else {
                None
            };
            if catch.is_none() && finally.is_none() {
                return Err(());
            }
            return Ok(Stmt::Try(body, catch, finally));
        }
        let s = if self.take("break") {
            Stmt::Break
        } else if self.take("continue") {
            Stmt::Continue
        } else if self.take("return") {
            Stmt::Return(if self.peek() == ";" {
                None
            } else {
                Some(self.expression()?)
            })
        } else if self.take("throw") {
            Stmt::Throw(self.expression()?)
        } else {
            Stmt::Expr(self.expression()?)
        };
        self.must(";")?;
        Ok(s)
    }
}
pub(super) fn parse(source: &str) -> Parse<Program> {
    let mut parser = Parser {
        tokens: scan(source)?,
        i: 0,
        functions: Vec::new(),
    };
    let mut body = Vec::new();
    while parser.token().kind != Kind::End {
        body.push(parser.statement()?)
    }
    Ok(Program {
        body,
        functions: parser.functions,
    })
}
