// Shared CLI, source generation and language primitives.
mod semantics;
mod syntax;
use semantics::{Program, Signature};
use std::{collections::HashMap, fmt::Write};
use syntax::{Block, Function, Id, Node, Stmt, Tree};
use Operator::*;
use Type::*;
type Outcome<T> = Result<T, &'static str>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Type {
    Int,
    Bool,
}
impl Type {
    fn name(self) -> &'static str {
        match self {
            Int => "int",
            Bool => "bool",
        }
    }
    fn show(self, n: i64) -> String {
        match self {
            Int => n.to_string(),
            Bool => (n != 0).to_string(),
        }
    }
    fn require(self, expected: Type) -> Outcome<()> {
        if self == expected {
            Ok(())
        } else {
            Err("type")
        }
    }
    fn parse(self, s: &str) -> Outcome<i64> {
        match (self, s) {
            (Bool, "true") => Ok(1),
            (Bool, "false") => Ok(0),
            (Int, _) => s.parse().map_err(|_| "type"),
            _ => Err("type"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Operator {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Not,
    Neg,
    Pos,
}
impl Operator {
    fn text(self) -> &'static str {
        match self {
            Add | Pos => "+",
            Sub | Neg => "-",
            Mul => "*",
            Div => "/",
            Rem => "%",
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            And => "&&",
            Or => "||",
            Not => "!",
        }
    }
    fn ty(self, left: Type, right: Type) -> Outcome<Type> {
        left.require(right)?;
        match self {
            Eq | Ne => Ok(Bool),
            And | Or | Not => {
                left.require(Bool)?;
                Ok(Bool)
            }
            Lt | Le | Gt | Ge => {
                left.require(Int)?;
                Ok(Bool)
            }
            _ => {
                left.require(Int)?;
                Ok(Int)
            }
        }
    }
    fn eval(self, a: i64, b: i64) -> Outcome<i64> {
        Ok(match self {
            Add => a + b,
            Sub => a - b,
            Mul => a * b,
            Div | Rem if b == 0 => return Err("zero"),
            Div => a / b,
            Rem => a % b,
            Eq => (a == b) as i64,
            Ne => (a != b) as i64,
            Lt => (a < b) as i64,
            Le => (a <= b) as i64,
            Gt => (a > b) as i64,
            Ge => (a >= b) as i64,
            And => a & b,
            Or => a | b,
            Not => 1 - a,
            Neg => -a,
            Pos => a,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Builtin {
    Abs,
    Min,
    Max,
    Clamp,
    Sign,
    Gcd,
    Pow,
    Even,
    Number,
}
impl Builtin {
    fn lookup(s: &str) -> Option<Self> {
        Some(match s {
            "abs" => Self::Abs,
            "min" => Self::Min,
            "max" => Self::Max,
            "clamp" => Self::Clamp,
            "sign" => Self::Sign,
            "gcd" => Self::Gcd,
            "pow" => Self::Pow,
            "even" => Self::Even,
            "number" => Self::Number,
            _ => return None,
        })
    }
    fn input(self) -> &'static [Type] {
        match self {
            Self::Min | Self::Max | Self::Gcd | Self::Pow => &[Int, Int],
            Self::Clamp => &[Int, Int, Int],
            Self::Number => &[Bool],
            _ => &[Int],
        }
    }
    fn output(self) -> Type {
        if self == Self::Even {
            Bool
        } else {
            Int
        }
    }
    fn eval(self, args: &[i64]) -> Outcome<i64> {
        let x = args[0];
        Ok(match self {
            Self::Abs => x.abs(),
            Self::Sign => x.signum(),
            Self::Min => x.min(args[1]),
            Self::Max => x.max(args[1]),
            Self::Clamp => x.max(args[1]).min(args[2]),
            Self::Gcd => {
                let (mut a, mut b) = (x.abs(), args[1].abs());
                while b != 0 {
                    (a, b) = (b, a % b)
                }
                a
            }
            Self::Pow => {
                if !(0..=30).contains(&args[1]) {
                    return Err("domain");
                }
                x.pow(args[1] as u32)
            }
            Self::Even => (x % 2 == 0) as i64,
            Self::Number => x,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Callable {
    Builtin(Builtin),
    User(usize),
}
impl Callable {
    fn signature(self, signatures: &[Signature]) -> (&[Type], Type) {
        match self {
            Self::Builtin(op) => (op.input(), op.output()),
            Self::User(index) => (&signatures[index].parameters, signatures[index].result),
        }
    }
}

fn generate(n: usize) -> String {
    let mut source = String::with_capacity(n * 420);
    for i in 0..n {
        let r = 3 + (i * 37 + 11) % 89;
        let b = 5 + (i * 13 + 7) % 71;
        writeln!(
            source,
            "fn quote{i}(units:int, loyal:bool)->int {{
    let unit:int = {r} + 2 * 3;
    var cost:int = units * unit;
    var j:int = 0;
    while j < 4 {{
        j += 1;
        if j == 2 && !loyal {{ continue; }}
        cost += (units + j * {b}) % 17;
    }}
    if loyal || units >= 80 {{
        cost -= discount(cost, {b});
    }} else {{
        cost += max(1, unit / 5);
    }}
    assert cost >= 0;
    return clamp(cost, 0, 50000);
}}"
        )
        .unwrap();
    }
    source.push_str(
        "fn discount(price:int, rate:int)->int {\n    return price * min(rate, 30) / 100;\n}\n",
    );
    source
}

fn benchmark(n: usize) -> Outcome<()> {
    let source = generate(n);
    let program = semantics::check(&source)?;
    let counts = program.counts();
    let mut vm = compile(program)?;
    let (mut total, mut hash) = (0, 0);
    for i in 0..n {
        for trial in 0..32 {
            let units = 1 + (i * 47 + trial * 19) % 120;
            let loyal = (i + trial) % 3 == 0;
            let result = vm.call(i, &[units as i64, loyal as i64])?;
            total += result;
            hash = (hash * 131 + result) % 1_000_000_007;
        }
    }
    println!(
        "rill_compiler {counts} calls={} total={total} checksum={hash}",
        32 * n
    );
    Ok(())
}

fn dispatch(args: &[String]) -> Outcome<()> {
    let command = args.first().ok_or("syntax")?.as_str();
    if let Ok(n) = command.parse::<usize>() {
        if !(1..=500_000).contains(&n) {
            return Err("domain");
        }
        return benchmark(n);
    }
    let file = args.get(1).ok_or("syntax")?;
    let source = std::fs::read_to_string(file).map_err(|_| "syntax")?;
    let program = semantics::check(&source)?;
    match command {
        "format" => syntax::format(&program.functions),
        "calls" | "lint" => program.report(command == "lint"),
        "check" => {
            let counts = program.counts();
            compile(program)?;
            println!("ok {counts}");
        }
        "eval" | "run" => {
            let (name, values): (&str, &[String]) = if command == "run" {
                ("main", &[])
            } else {
                (args.get(2).ok_or("unknown")?, &args[3..])
            };
            let index = *program.names.get(name).ok_or("unknown")?;
            let signature = &program.signatures[index];
            if signature.parameters.len() != values.len() {
                return Err("arity");
            }
            let args = signature
                .parameters
                .iter()
                .zip(values)
                .map(|(ty, s)| ty.parse(s))
                .collect::<Outcome<Vec<_>>>()?;
            let result = signature.result;
            let value = compile(program)?.call(index, &args)?;
            println!("return {}", result.show(value));
        }
        _ => return Err("syntax"),
    }
    Ok(())
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let Err(kind) = dispatch(&args) {
        println!("error {kind}")
    }
}
