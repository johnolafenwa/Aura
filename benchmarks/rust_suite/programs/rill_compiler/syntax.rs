// The lexer borrows name and operator text from the source. A syntax tree
// owns its expression arena. Node IDs stay local to one function.
use crate::{Callable, Operator, Operator::*, Outcome, Type, Type::*};
use std::fmt::Write;

#[derive(Clone, Copy)]
enum Token<'s> {
    Name(&'s str),
    Literal(i64),
    Symbol(&'s str),
    End,
}

fn number(token: &str) -> Outcome<i64> {
    let (radix, digits) = if let Some(d) = token.strip_prefix("0x") {
        (16, d)
    } else if let Some(d) = token.strip_prefix("0b") {
        (2, d)
    } else {
        (10, token)
    };
    let mut last_digit = false;
    let mut n = 0;
    for c in digits.chars() {
        if last_digit && c == '_' {
            last_digit = false;
            continue;
        }
        n = n * radix as i64 + c.to_digit(radix).ok_or("lex")? as i64;
        if n > 1_000_000_000 {
            return Err("lex");
        }
        last_digit = true;
    }
    if !last_digit {
        return Err("lex");
    }
    Ok(n)
}

fn lex(source: &str) -> Outcome<Vec<Token<'_>>> {
    let bytes = source.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let c = bytes[i];
        i += 1;
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'/' && bytes.get(i) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1
            }
            continue;
        }
        if c == b'/' && bytes.get(i) == Some(&b'*') {
            i += 1;
            i += source[i..].find("*/").ok_or("lex")? + 2;
            continue;
        }
        if c.is_ascii_alphanumeric() || c == b'_' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1
            }
            let word = &source[start..i];
            if c.is_ascii_digit() {
                result.push(Token::Literal(number(word)?));
            } else if matches!(
                word,
                "fn" | "int"
                    | "bool"
                    | "let"
                    | "var"
                    | "if"
                    | "else"
                    | "while"
                    | "print"
                    | "return"
                    | "assert"
                    | "break"
                    | "continue"
                    | "true"
                    | "false"
            ) {
                result.push(Token::Symbol(word));
            } else {
                result.push(Token::Name(word));
            }
            continue;
        }
        if i < bytes.len()
            && matches!(
                (c, bytes[i]),
                (b'-', b'>')
                    | (b'&', b'&')
                    | (b'|', b'|')
                    | (
                        b'!' | b'=' | b'+' | b'-' | b'*' | b'/' | b'%' | b'<' | b'>',
                        b'='
                    )
            )
        {
            i += 1
        } else if !b"(){}:;,?+-*/%!=<>".contains(&c) {
            return Err("lex");
        }
        result.push(Token::Symbol(&source[start..i]));
    }
    result.push(Token::End);
    Ok(result)
}

pub type Id = usize;
#[derive(Clone, Copy)]
pub struct Binding<'s> {
    pub name: &'s str,
    pub ty: Type,
    pub slot: usize,
    pub mutable: bool,
}

pub enum Node<'s> {
    Literal(i64),
    Variable(&'s str, usize),
    Call(&'s str, Vec<Id>, Callable),
    Prefix(Operator, Id),
    Binary(Operator, Id, Id),
    Choose(Id, Id, Id),
}
pub struct Expr<'s> {
    pub node: Node<'s>,
    pub ty: Type,
}
pub type Tree<'s> = Vec<Expr<'s>>;
pub type Block<'s> = Vec<Stmt<'s>>;
pub enum Stmt<'s> {
    Declare(Binding<'s>, Id),
    Assign(&'s str, usize, Option<Operator>, Id),
    Print(Id),
    Assert(Id),
    Return(Id),
    If(Id, Block<'s>, Option<Block<'s>>),
    While(Id, Block<'s>),
    Block(Block<'s>),
    Break,
    Continue,
}
pub struct Function<'s> {
    pub name: &'s str,
    pub params: Vec<Binding<'s>>,
    pub result: Type,
    pub expressions: Tree<'s>,
    pub body: Block<'s>,
    pub slots: Vec<Type>,
}

struct Parser<'s> {
    tokens: Vec<Token<'s>>,
    at: usize,
    tree: Tree<'s>,
}

impl<'s> Parser<'s> {
    fn token(&self) -> Token<'s> {
        self.tokens[self.at]
    }
    fn accept(&mut self, keyword: &str) -> bool {
        if matches!(self.token(),Token::Symbol(k) if k==keyword) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, keyword: &str) -> Outcome<()> {
        if self.accept(keyword) {
            Ok(())
        } else {
            Err("syntax")
        }
    }
    fn ty(&mut self) -> Outcome<Type> {
        if self.accept("int") {
            Ok(Int)
        } else if self.accept("bool") {
            Ok(Bool)
        } else {
            Err("syntax")
        }
    }
    fn name(&mut self) -> Outcome<&'s str> {
        if let Token::Name(name) = self.token() {
            self.at += 1;
            Ok(name)
        } else {
            Err("syntax")
        }
    }
    fn binding(&mut self, mutable: bool) -> Outcome<Binding<'s>> {
        let name = self.name()?;
        self.expect(":")?;
        Ok(Binding {
            name,
            mutable,
            ty: self.ty()?,
            slot: 0,
        })
    }
    fn node(&mut self, node: Node<'s>, ty: Type) -> Id {
        let id = self.tree.len();
        self.tree.push(Expr { node, ty });
        id
    }
    fn primary(&mut self) -> Outcome<Id> {
        let tok = self.token();
        self.at += 1;
        Ok(match tok {
            Token::Name(name) => {
                if self.accept("(") {
                    let mut args = Vec::new();
                    if !self.accept(")") {
                        loop {
                            args.push(self.expression()?);
                            if self.accept(")") {
                                break;
                            }
                            self.expect(",")?;
                        }
                    }
                    self.node(Node::Call(name, args, Callable::User(0)), Int)
                } else {
                    self.node(Node::Variable(name, 0), Int)
                }
            }
            Token::Literal(n) => self.node(Node::Literal(n), Int),
            Token::Symbol(b @ ("true" | "false")) => {
                self.node(Node::Literal((b == "true") as i64), Bool)
            }
            Token::Symbol("(") => {
                let inner = self.expression()?;
                self.expect(")")?;
                inner
            }
            Token::Symbol(prefix @ ("!" | "-" | "+")) => {
                let op = match prefix {
                    "!" => Not,
                    "-" => Neg,
                    _ => Pos,
                };
                let arg = self.primary()?;
                self.node(Node::Prefix(op, arg), Int)
            }
            _ => return Err("syntax"),
        })
    }
    fn binary(&mut self, min_prec: u8) -> Outcome<Id> {
        let mut left = self.primary()?;
        while let Token::Symbol(symbol) = self.token() {
            let (prec, op) = match symbol {
                "||" => (1, Or),
                "&&" => (2, And),
                "==" => (3, Eq),
                "!=" => (3, Ne),
                "<" => (4, Lt),
                "<=" => (4, Le),
                ">" => (4, Gt),
                ">=" => (4, Ge),
                "+" => (5, Add),
                "-" => (5, Sub),
                "*" => (6, Mul),
                "/" => (6, Div),
                "%" => (6, Rem),
                _ => break,
            };
            if prec < min_prec {
                break;
            }
            self.at += 1;
            let right = self.binary(prec + 1)?;
            left = self.node(Node::Binary(op, left, right), Int);
        }
        Ok(left)
    }
    fn expression(&mut self) -> Outcome<Id> {
        let condition = self.binary(1)?;
        if !self.accept("?") {
            return Ok(condition);
        }
        let yes = self.expression()?;
        self.expect(":")?;
        let no = self.expression()?;
        Ok(self.node(Node::Choose(condition, yes, no), Int))
    }
    fn statement(&mut self) -> Outcome<Stmt<'s>> {
        let stmt = match self.token() {
            Token::Symbol(decl @ ("let" | "var")) => {
                self.at += 1;
                let binding = self.binding(decl == "var")?;
                self.expect("=")?;
                Stmt::Declare(binding, self.expression()?)
            }
            Token::Name(name) => {
                self.at += 1;
                let op = match self.token() {
                    Token::Symbol("=") => None,
                    Token::Symbol("+=") => Some(Add),
                    Token::Symbol("-=") => Some(Sub),
                    Token::Symbol("*=") => Some(Mul),
                    Token::Symbol("/=") => Some(Div),
                    Token::Symbol("%=") => Some(Rem),
                    _ => return Err("syntax"),
                };
                self.at += 1;
                Stmt::Assign(name, 0, op, self.expression()?)
            }
            Token::Symbol("{") => return Ok(Stmt::Block(self.block()?)),
            Token::Symbol(keyword) => {
                self.at += 1;
                match keyword {
                    "break" => Stmt::Break,
                    "continue" => Stmt::Continue,
                    "print" => Stmt::Print(self.expression()?),
                    "assert" => Stmt::Assert(self.expression()?),
                    "return" => Stmt::Return(self.expression()?),
                    "while" => return Ok(Stmt::While(self.expression()?, self.block()?)),
                    "if" => {
                        let cond = self.expression()?;
                        let yes = self.block()?;
                        let no = if self.accept("else") {
                            Some(self.block()?)
                        } else {
                            None
                        };
                        return Ok(Stmt::If(cond, yes, no));
                    }
                    _ => return Err("syntax"),
                }
            }
            _ => return Err("syntax"),
        };
        self.expect(";")?;
        Ok(stmt)
    }
    fn block(&mut self) -> Outcome<Block<'s>> {
        self.expect("{")?;
        let mut body = Vec::new();
        while !self.accept("}") {
            body.push(self.statement()?)
        }
        Ok(body)
    }
    fn function(&mut self) -> Outcome<Function<'s>> {
        self.expect("fn")?;
        let name = self.name()?;
        let mut params = Vec::new();
        self.expect("(")?;
        if !self.accept(")") {
            loop {
                params.push(self.binding(false)?);
                if self.accept(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        self.expect("->")?;
        let result = self.ty()?;
        let body = self.block()?;
        Ok(Function {
            name,
            params,
            result,
            body,
            expressions: std::mem::take(&mut self.tree),
            slots: vec![],
        })
    }
}

pub fn parse(source: &str) -> Outcome<Vec<Function<'_>>> {
    let mut parser = Parser {
        tokens: lex(source)?,
        at: 0,
        tree: vec![],
    };
    let mut program = Vec::new();
    while !matches!(parser.token(), Token::End) {
        program.push(parser.function()?)
    }
    if program.is_empty() {
        return Err("syntax");
    }
    Ok(program)
}

fn render(tree: &Tree, id: Id) -> String {
    let recurse = |n| render(tree, n);
    match &tree[id].node {
        Node::Literal(n) => tree[id].ty.show(*n),
        Node::Variable(name, _) => name.to_string(),
        Node::Call(name, args, _) => format!(
            "{}({})",
            name,
            args.iter()
                .map(|&x| recurse(x))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Node::Prefix(op, x) => format!("({}{})", op.text(), recurse(*x)),
        Node::Binary(op, x, y) => format!("({} {} {})", recurse(*x), op.text(), recurse(*y)),
        Node::Choose(c, x, y) => format!("({} ? {} : {})", recurse(*c), recurse(*x), recurse(*y)),
    }
}

fn render_block(output: &mut String, tree: &Tree, body: &Block, depth: usize) {
    let expr = |id: &Id| render(tree, *id);
    let indent = "    ".repeat(depth);
    output.push_str("{\n");
    for statement in body {
        output.push_str(&indent);
        output.push_str("    ");
        match statement {
            Stmt::Declare(b, x) => {
                let keyword = if b.mutable { "var" } else { "let" };
                write!(
                    output,
                    "{keyword} {}: {} = {};",
                    b.name,
                    b.ty.name(),
                    expr(x)
                )
                .unwrap();
            }
            Stmt::Assign(name, _, op, x) => {
                let symbol = op.map(|o| o.text()).unwrap_or("");
                write!(output, "{name} {symbol}= {};", expr(x)).unwrap();
            }
            Stmt::Print(x) => write!(output, "print {};", expr(x)).unwrap(),
            Stmt::Assert(x) => write!(output, "assert {};", expr(x)).unwrap(),
            Stmt::Return(x) => write!(output, "return {};", expr(x)).unwrap(),
            Stmt::Break => output.push_str("break;"),
            Stmt::Continue => output.push_str("continue;"),
            Stmt::Block(inner) => render_block(output, tree, inner, depth + 1),
            Stmt::If(c, yes, no) => {
                write!(output, "if {} ", expr(c)).unwrap();
                render_block(output, tree, yes, depth + 1);
                if let Some(no) = no {
                    output.push_str(" else ");
                    render_block(output, tree, no, depth + 1);
                }
            }
            Stmt::While(c, inner) => {
                write!(output, "while {} ", expr(c)).unwrap();
                render_block(output, tree, inner, depth + 1)
            }
        }
        output.push('\n');
    }
    output.push_str(&indent);
    output.push('}');
}
pub fn format(functions: &[Function]) {
    for (i, f) in functions.iter().enumerate() {
        if i > 0 {
            println!()
        }
        let params = f
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, p.ty.name()))
            .collect::<Vec<_>>()
            .join(", ");
        let mut line = format!("fn {}({params}) -> {} ", f.name, f.result.name());
        render_block(&mut line, &f.expressions, &f.body, 0);
        println!("{line}");
    }
}
