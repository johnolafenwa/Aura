// Parses infix expressions into trees, simplifies them, and evaluates them.
use std::collections::HashMap;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone, Copy)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

enum Token {
    Number(f64),
    Name(String),
    Operator(Op),
    Open,
    Close,
    End,
}

enum Expr {
    Number(f64),
    Name(String),
    Negate(Box<Expr>),
    Binary {
        op: Op,
        left: Box<Expr>,
        right: Box<Expr>,
    },
}

fn generate(rng: &mut Rng, depth: i64) -> String {
    let r = rng.next() % 10;
    if depth == 0 || r == 0 {
        if rng.next() % 2 == 0 {
            let names = ["x", "y", "rate"];
            return names[rng.next() as usize % 3].to_string();
        }
        return (rng.next() % 12).to_string();
    }
    if r == 1 {
        return format!("-({})", generate(rng, depth - 1));
    }
    let symbols = [" + ", " - ", " * ", " / "];
    let left = generate(rng, depth - 1);
    let symbol = symbols[rng.next() as usize % 4];
    let right = generate(rng, depth - 1);
    if rng.next() % 3 == 0 {
        return format!("({left}{symbol}{right})");
    }
    format!("{left}{symbol}{right}")
}

fn tokenize(text: &str) -> Vec<Token> {
    let source = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < source.len() {
        let c = source[i];
        if c == b' ' {
            i += 1;
        } else if c.is_ascii_digit() {
            let mut value = 0.0;
            while i < source.len() && source[i].is_ascii_digit() {
                value = value * 10.0 + (source[i] - b'0') as f64;
                i += 1;
            }
            tokens.push(Token::Number(value));
        } else if c.is_ascii_lowercase() {
            let start = i;
            while i < source.len() && source[i].is_ascii_lowercase() {
                i += 1;
            }
            tokens.push(Token::Name(text[start..i].to_string()));
        } else {
            tokens.push(match c {
                b'+' => Token::Operator(Op::Add),
                b'-' => Token::Operator(Op::Sub),
                b'*' => Token::Operator(Op::Mul),
                b'/' => Token::Operator(Op::Div),
                b'(' => Token::Open,
                _ => Token::Close,
            });
            i += 1;
        }
    }
    tokens.push(Token::End);
    tokens
}

fn power(op: Op) -> i64 {
    match op {
        Op::Add | Op::Sub => 1,
        Op::Mul | Op::Div => 2,
    }
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
}

impl Parser {
    fn parse(&mut self, minimum: i64) -> Expr {
        let mut left = self.prefix();
        while let Token::Operator(op) = self.tokens[self.position] {
            if power(op) < minimum {
                break;
            }
            self.position += 1;
            let right = self.parse(power(op) + 1);
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        left
    }

    fn prefix(&mut self) -> Expr {
        self.position += 1;
        match &self.tokens[self.position - 1] {
            Token::Number(value) => Expr::Number(*value),
            Token::Name(name) => Expr::Name(name.clone()),
            Token::Open => {
                let inner = self.parse(1);
                self.position += 1;
                inner
            }
            _ => Expr::Negate(Box::new(self.parse(3))),
        }
    }
}

fn apply(op: Op, left: f64, right: f64) -> f64 {
    match op {
        Op::Add => left + right,
        Op::Sub => left - right,
        Op::Mul => left * right,
        Op::Div => {
            if right == 0.0 {
                0.0
            } else {
                left / right
            }
        }
    }
}

fn is_number(expr: &Expr, wanted: f64) -> bool {
    matches!(expr, Expr::Number(value) if *value == wanted)
}

fn fold(expr: Expr) -> Expr {
    match expr {
        Expr::Negate(inner) => match fold(*inner) {
            Expr::Number(value) => Expr::Number(-value),
            Expr::Negate(original) => *original,
            other => Expr::Negate(Box::new(other)),
        },
        Expr::Binary { op, left, right } => {
            let a = fold(*left);
            let b = fold(*right);
            if let (Expr::Number(x), Expr::Number(y)) = (&a, &b) {
                return Expr::Number(apply(op, *x, *y));
            }
            match op {
                Op::Add if is_number(&a, 0.0) => return b,
                Op::Add | Op::Sub if is_number(&b, 0.0) => return a,
                Op::Mul if is_number(&a, 0.0) || is_number(&b, 0.0) => return Expr::Number(0.0),
                Op::Mul if is_number(&a, 1.0) => return b,
                Op::Mul | Op::Div if is_number(&b, 1.0) => return a,
                _ => {}
            }
            Expr::Binary {
                op,
                left: Box::new(a),
                right: Box::new(b),
            }
        }
        other => other,
    }
}

fn count_nodes(expr: &Expr) -> i64 {
    match expr {
        Expr::Negate(inner) => 1 + count_nodes(inner),
        Expr::Binary { left, right, .. } => 1 + count_nodes(left) + count_nodes(right),
        _ => 1,
    }
}

fn write(expr: &Expr, minimum: i64, out: &mut String) {
    match expr {
        Expr::Number(value) => out.push_str(&format!("{value:.2}")),
        Expr::Name(name) => out.push_str(name),
        Expr::Negate(inner) => {
            out.push('-');
            write(inner, 3, out);
        }
        Expr::Binary { op, left, right } => {
            let level = power(*op);
            if level < minimum {
                out.push('(');
            }
            write(left, level, out);
            out.push_str(match op {
                Op::Add => " + ",
                Op::Sub => " - ",
                Op::Mul => " * ",
                Op::Div => " / ",
            });
            write(right, level + 1, out);
            if level < minimum {
                out.push(')');
            }
        }
    }
}

fn evaluate(expr: &Expr, variables: &HashMap<String, f64>) -> f64 {
    match expr {
        Expr::Number(value) => *value,
        Expr::Name(name) => variables[name],
        Expr::Negate(inner) => -evaluate(inner, variables),
        Expr::Binary { op, left, right } => {
            apply(*op, evaluate(left, variables), evaluate(right, variables))
        }
    }
}

fn main() {
    let count: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 59 };
    let variables: HashMap<String, f64> = [("x", 3.0), ("y", 0.5), ("rate", 7.25)]
        .map(|(k, v)| (k.to_string(), v))
        .into();
    let mut before = 0;
    let mut after = 0;
    let mut length = 0;
    let mut check = 0.0;
    for _ in 0..count {
        let source = generate(&mut rng, 5);
        let mut parser = Parser {
            tokens: tokenize(&source),
            position: 0,
        };
        let tree = parser.parse(1);
        before += count_nodes(&tree);
        let simple = fold(tree);
        after += count_nodes(&simple);
        let mut text = String::new();
        write(&simple, 0, &mut text);
        length += text.len();
        let value = evaluate(&simple, &variables);
        if value.abs() < 1000000.0 {
            check += value;
        }
    }
    println!(
        "pratt_parser_and_folding expressions={count} before={before} after={after} text={length} check={check:.3}"
    );
}
