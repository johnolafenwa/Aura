// Parses infix expressions into trees, simplifies them, and evaluates them.
// The tree is a list of small nodes that is used again for each expression, and
// the parser reads tokens straight from the source.
use std::io::Write;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Clone, Copy)]
enum Token {
    Number(f64),
    Name(u8),
    Operator(Op),
    Open,
    Close,
    End,
}

#[derive(Clone, Copy)]
enum Expr {
    Number(f64),
    Name(u8),
    Negate(u32),
    Binary(Op, u32, u32),
}

const NAMES: [&str; 3] = ["x", "y", "rate"];

fn generate(rng: &mut Rng, depth: i64, out: &mut Vec<u8>) {
    let r = rng.next() % 10;
    if depth == 0 || r == 0 {
        if rng.next() % 2 == 0 {
            out.extend_from_slice(NAMES[rng.next() as usize % 3].as_bytes());
        } else {
            let value = (rng.next() % 12) as u8;
            if value >= 10 {
                out.push(b'1');
            }
            out.push(b'0' + value % 10);
        }
        return;
    }
    if r == 1 {
        out.extend_from_slice(b"-(");
        generate(rng, depth - 1, out);
        out.push(b')');
        return;
    }
    let start = out.len();
    generate(rng, depth - 1, out);
    out.extend_from_slice([b" + ", b" - ", b" * ", b" / "][rng.next() as usize % 4]);
    generate(rng, depth - 1, out);
    if rng.next() % 3 == 0 {
        out.insert(start, b'(');
        out.push(b')');
    }
}

fn power(op: Op) -> u8 {
    match op {
        Op::Add | Op::Sub => 1,
        Op::Mul | Op::Div => 2,
    }
}

struct Parser<'a> {
    source: &'a [u8],
    position: usize,
    token: Token,
    nodes: &'a mut Vec<Expr>,
}

impl Parser<'_> {
    /// Moves to the next token and returns the one before it.
    fn advance(&mut self) -> Token {
        let source = self.source;
        let mut i = self.position;
        while i < source.len() && source[i] == b' ' {
            i += 1;
        }
        let next = if i == source.len() {
            Token::End
        } else {
            let c = source[i];
            i += 1;
            match c {
                b'0'..=b'9' => {
                    let mut value = (c - b'0') as f64;
                    while i < source.len() && source[i].is_ascii_digit() {
                        value = value * 10.0 + (source[i] - b'0') as f64;
                        i += 1;
                    }
                    Token::Number(value)
                }
                b'a'..=b'z' => {
                    let start = i - 1;
                    while i < source.len() && source[i].is_ascii_lowercase() {
                        i += 1;
                    }
                    let name = &source[start..i];
                    Token::Name(NAMES.iter().position(|n| n.as_bytes() == name).unwrap() as u8)
                }
                b'+' => Token::Operator(Op::Add),
                b'-' => Token::Operator(Op::Sub),
                b'*' => Token::Operator(Op::Mul),
                b'/' => Token::Operator(Op::Div),
                b'(' => Token::Open,
                _ => Token::Close,
            }
        };
        self.position = i;
        std::mem::replace(&mut self.token, next)
    }

    fn node(&mut self, expr: Expr) -> u32 {
        self.nodes.push(expr);
        self.nodes.len() as u32 - 1
    }

    fn parse(&mut self, minimum: u8) -> u32 {
        let mut left = self.prefix();
        while let Token::Operator(op) = self.token {
            if power(op) < minimum {
                break;
            }
            self.advance();
            let right = self.parse(power(op) + 1);
            left = self.node(Expr::Binary(op, left, right));
        }
        left
    }

    fn prefix(&mut self) -> u32 {
        match self.advance() {
            Token::Number(value) => self.node(Expr::Number(value)),
            Token::Name(name) => self.node(Expr::Name(name)),
            Token::Open => {
                let inner = self.parse(1);
                self.advance();
                inner
            }
            _ => {
                let inner = self.parse(3);
                self.node(Expr::Negate(inner))
            }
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

/// Simplifies a tree in place and returns its new root.
fn fold(nodes: &mut [Expr], at: u32) -> u32 {
    match nodes[at as usize] {
        Expr::Negate(inner) => {
            let inner = fold(nodes, inner);
            match nodes[inner as usize] {
                Expr::Number(value) => nodes[at as usize] = Expr::Number(-value),
                Expr::Negate(original) => return original,
                _ => nodes[at as usize] = Expr::Negate(inner),
            }
            at
        }
        Expr::Binary(op, left, right) => {
            let a = fold(nodes, left);
            let b = fold(nodes, right);
            let number = |i: u32| match nodes[i as usize] {
                Expr::Number(value) => Some(value),
                _ => None,
            };
            let (x, y) = (number(a), number(b));
            if let (Some(x), Some(y)) = (x, y) {
                nodes[at as usize] = Expr::Number(apply(op, x, y));
                return at;
            }
            match op {
                Op::Add if x == Some(0.0) => return b,
                Op::Add | Op::Sub if y == Some(0.0) => return a,
                Op::Mul if x == Some(0.0) || y == Some(0.0) => {
                    nodes[at as usize] = Expr::Number(0.0);
                    return at;
                }
                Op::Mul if x == Some(1.0) => return b,
                Op::Mul | Op::Div if y == Some(1.0) => return a,
                _ => {}
            }
            nodes[at as usize] = Expr::Binary(op, a, b);
            at
        }
        _ => at,
    }
}

fn write_number(value: f64, out: &mut Vec<u8>) {
    // Small whole numbers need no rounding. Minus zero keeps its sign.
    let whole = value as i32;
    if whole as f64 == value && (whole != 0 || value.is_sign_positive()) {
        let mut buffer = itoa::Buffer::new();
        out.extend_from_slice(buffer.format(whole).as_bytes());
        out.extend_from_slice(b".00");
    } else {
        write!(out, "{value:.2}").unwrap();
    }
}

/// Writes a tree, and returns its number of nodes and its value.
fn finish(nodes: &[Expr], at: u32, minimum: u8, out: &mut Vec<u8>) -> (i64, f64) {
    match nodes[at as usize] {
        Expr::Number(value) => {
            write_number(value, out);
            (1, value)
        }
        Expr::Name(name) => {
            out.extend_from_slice(NAMES[name as usize].as_bytes());
            (1, [3.0, 0.5, 7.25][name as usize])
        }
        Expr::Negate(inner) => {
            out.push(b'-');
            let (count, value) = finish(nodes, inner, 3, out);
            (count + 1, -value)
        }
        Expr::Binary(op, left, right) => {
            let level = power(op);
            if level < minimum {
                out.push(b'(');
            }
            let (a, x) = finish(nodes, left, level, out);
            out.extend_from_slice(match op {
                Op::Add => b" + ",
                Op::Sub => b" - ",
                Op::Mul => b" * ",
                Op::Div => b" / ",
            });
            let (b, y) = finish(nodes, right, level + 1, out);
            if level < minimum {
                out.push(b')');
            }
            (a + b + 1, apply(op, x, y))
        }
    }
}

fn main() {
    let count: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 59 };
    let mut before = 0;
    let mut after = 0;
    let mut length = 0;
    let mut check = 0.0;
    let mut source = Vec::new();
    let mut nodes = Vec::new();
    let mut text = Vec::new();
    for _ in 0..count {
        source.clear();
        nodes.clear();
        text.clear();
        generate(&mut rng, 5, &mut source);
        let mut parser = Parser {
            source: &source,
            position: 0,
            token: Token::End,
            nodes: &mut nodes,
        };
        parser.advance();
        let root = parser.parse(1);
        // Every node is in the tree.
        before += nodes.len();
        let root = fold(&mut nodes, root);
        let (size, value) = finish(&nodes, root, 0, &mut text);
        after += size;
        length += text.len();
        if value.abs() < 1000000.0 {
            check += value;
        }
    }
    println!(
        "pratt_parser_and_folding expressions={count} before={before} after={after} text={length} check={check:.3}"
    );
}
