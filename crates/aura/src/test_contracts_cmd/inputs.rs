//! Search hints only. The harness checks every candidate against the real
//! preconditions, including conditions outside the solver fragment.
use aura_compiler::ast::{
    BinaryOp, ContractKind, Expr, ExprKind, FunctionDecl, TypeRef, TypeRefKind, UnaryOp,
};
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

enum Domain {
    Integer { signed: bool, max: u128 },
    Bool,
    Float,
    Text,
    List(Box<Domain>),
}

impl Domain {
    fn parse(ty: &TypeRef) -> Option<Self> {
        let TypeRefKind::Named { name, args } = &ty.kind else {
            return None;
        };
        Some(match (name.as_str(), args.as_slice()) {
            ("list", [element]) if matches!(&element.kind, TypeRefKind::Named { args, .. } if args.is_empty()) => {
                Self::List(Box::new(Self::parse(element)?))
            }
            ("str", []) => Self::Text,
            ("bool", []) => Self::Bool,
            ("float32" | "float64", []) => Self::Float,
            (_, []) => {
                let signed = !name.starts_with('u');
                let width: u32 = name
                    .strip_prefix('u')
                    .unwrap_or(name)
                    .strip_prefix("int")?
                    .parse()
                    .ok()?;
                if !matches!(width, 8 | 16 | 32 | 64 | 128) {
                    return None;
                }
                Self::Integer {
                    signed,
                    max: u128::MAX >> (128 - width + u32::from(signed)),
                }
            }
            _ => return None,
        })
    }

    fn draw(&self, round: usize, rng: &mut Random) -> String {
        match self {
            Self::Integer { signed, max } => match round {
                0 => "0".into(),
                1 if *signed => "-1".into(),
                1 => (max - 1).to_string(),
                2 => "1".into(),
                3 => max.to_string(),
                4 if *signed => format!("-{}", max + 1),
                4 => "2".into(),
                _ => {
                    let bits = (u128::from(rng.next()) << 64) | u128::from(rng.next());
                    let value = bits & max;
                    if *signed && (bits & (max + 1)) != 0 {
                        format!("-{}", value + 1)
                    } else {
                        value.to_string()
                    }
                }
            },
            Self::Bool => (if round < 2 {
                round == 1
            } else {
                rng.next() & 1 == 1
            })
            .to_string(),
            Self::Float => match round {
                0 => "0.0".into(),
                1 => "-1.0".into(),
                2 => "1.0".into(),
                _ => format!("{}.5", rng.next() as i16),
            },
            Self::Text => match round {
                0 => "\"\"".into(),
                1 => "\"a\"".into(),
                2 => "\"é🎉\"".into(),
                _ => format!("\"{}\"", rng.next()),
            },
            Self::List(item) => {
                let len = if round < 3 {
                    round
                } else {
                    (rng.next() % 9) as usize
                };
                let items = (0..len)
                    .map(|i| item.draw(round + i, rng))
                    .collect::<Vec<_>>();
                format!("[{}]", items.join(", "))
            }
        }
    }
}

// SplitMix64 keeps a seed reproducible on all host platforms.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
}

pub(super) fn candidates(
    function: &FunctionDecl,
    seed: u64,
    cases: usize,
    timeout_ms: u64,
) -> Result<Vec<Vec<String>>, String> {
    let domains = function
        .params
        .iter()
        .map(|p| Domain::parse(&p.ty).ok_or_else(|| format!("unsupported type for {}", p.name)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut rng = Random(seed);
    let model = solve(function, &domains, timeout_ms);
    let samples = (0..).map(|round| domains.iter().map(|d| d.draw(round, &mut rng)).collect());
    Ok(model
        .into_iter()
        .chain(samples)
        .take(cases.saturating_mul(4))
        .collect())
}

fn operator(op: BinaryOp) -> Option<&'static str> {
    use BinaryOp::*;
    Some(match op {
        Eq => "=",
        NotEq => "distinct",
        Less => "<",
        LessEq => "<=",
        Greater => ">",
        GreaterEq => ">=",
        Add => "+",
        Sub => "-",
        Mul => "*",
        FloorDiv => "div",
        Mod => "mod",
        And => "and",
        Or => "or",
        _ => return None,
    })
}

// Only fixed operators, numeric literals and synthetic parameter names
// reach Z3. Ignore unsupported clauses and reject unsuitable models at entry.
fn term(expr: &Expr, f: &FunctionDecl) -> Option<String> {
    let lower = |e| term(e, f);
    Some(match &expr.kind {
        ExprKind::Name(name) => format!("p{}", f.params.iter().position(|p| p.name == *name)?),
        ExprKind::Int(n) => n.to_string(),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Group(x) => lower(x)?,
        ExprKind::Unary { op, expr } => {
            let op = match op {
                UnaryOp::Neg => "-",
                UnaryOp::Not => "not",
                _ => return None,
            };
            format!("({op} {})", lower(expr)?)
        }
        ExprKind::Binary { op, left, right } => {
            format!("({} {} {})", operator(*op)?, lower(left)?, lower(right)?)
        }
        ExprKind::CompareChain { first, links } => {
            let mut result = String::from("(and");
            let mut left = lower(first)?;
            for link in links {
                let op = operator(link.op.as_binary_op()?)?;
                let right = lower(&link.operand)?;
                result.push_str(&format!(" ({op} {left} {right})"));
                left = right;
            }
            result + ")"
        }
        _ => return None,
    })
}

fn solve(f: &FunctionDecl, domains: &[Domain], timeout_ms: u64) -> Option<Vec<String>> {
    let conditions = f
        .contracts
        .iter()
        .filter(|c| c.kind == ContractKind::Requires)
        .filter_map(|c| term(&c.condition, f))
        .collect::<Vec<_>>();
    if conditions.is_empty() || timeout_ms == 0 {
        return None;
    }
    let mut query = String::new();
    for (i, domain) in domains.iter().enumerate() {
        match domain {
            Domain::Integer { signed, max } => {
                let min = if *signed {
                    format!("(- {})", max + 1)
                } else {
                    "0".into()
                };
                query.push_str(&format!(
                    "(declare-const p{i} Int)\n(assert (<= {min} p{i} {max}))\n"
                ));
            }
            Domain::Bool => query.push_str(&format!("(declare-const p{i} Bool)\n")),
            _ => return None,
        }
    }
    for condition in conditions {
        query.push_str(&format!("(assert {condition})\n"));
    }
    query.push_str("(check-sat)\n");
    for i in 0..domains.len() {
        query.push_str(&format!("(eval p{i})\n"));
    }
    let name = if cfg!(windows) { "z3.exe" } else { "z3" };
    let bundled = std::env::current_exe()
        .ok()?
        .parent()?
        .join("solver")
        .join(name);
    let solver = if bundled.is_file() {
        bundled
    } else {
        PathBuf::from(name)
    };
    let mut child = Command::new(solver)
        .args([
            "-in",
            "-smt2",
            &format!("-t:{timeout_ms}"),
            &format!("-T:{}", timeout_ms.div_ceil(1000)),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let written = child.stdin.take()?.write_all(query.as_bytes());
    let output = child.wait_with_output().ok()?;
    written.ok()?;
    let text = std::str::from_utf8(&output.stdout).ok()?;
    let mut lines = text.lines();
    if lines.next()? != "sat" {
        return None;
    }
    domains
        .iter()
        .map(|domain| {
            let value = lines.next()?.trim();
            match domain {
                Domain::Bool if matches!(value, "true" | "false") => Some(value.to_owned()),
                Domain::Integer { signed: true, .. } => {
                    let value = value.replace("(- ", "-").replace(')', "");
                    Some(value.parse::<i128>().ok()?.to_string())
                }
                Domain::Integer { .. } => Some(value.parse::<u128>().ok()?.to_string()),
                _ => None,
            }
        })
        .collect()
}
