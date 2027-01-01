//! Values hold heap indices. Environments and objects belong to one run,
//! so even recursive closures and cyclic user objects die with the run.
use crate::{Frames, Slot, EXPERT};
use std::{env, fs, io, rc::Rc};
mod arrays;
mod eval;
mod json;
mod native;
mod pattern;
mod properties;
mod syntax;
mod text;
use pattern::Pattern;
use syntax::{Block, Expr, Function, Program, Stmt};
type S = Rc<str>;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Val {
    Undef,
    Null,
    Bool(bool),
    Num(i64),
    Str(S),
    Object(usize),
    Function(usize),
    Builtin(&'static str),
}
use Val::{Bool, Builtin, Null, Num, Object, Str, Undef};

#[derive(Debug)]
enum Signal {
    Fault(&'static str),
    Throw(Val),
    Return(Val),
    Break,
    Continue,
}
use Signal::Fault;
type Run<T = Val> = Result<T, Signal>;
fn ensure(ok: bool, reason: &'static str) -> Run<()> {
    if ok {
        Ok(())
    } else {
        Err(Fault(reason))
    }
}
fn arity(args: &[Val], min: usize, max: usize) -> Run<()> {
    ensure((min..=max).contains(&args.len()), "arity")
}
fn exact(args: &[Val], n: usize) -> Run<()> {
    arity(args, n, n)
}
fn bounded(n: i64, lo: i64, hi: i64) -> Run<i64> {
    ensure((lo..=hi).contains(&n), "range")?;
    Ok(n)
}
fn string(s: impl Into<S>) -> Val {
    Str(s.into())
}
fn parse_number(s: &str, radix: i64) -> Run<i64> {
    let radix = bounded(radix, 2, 36)? as u32;
    let s = s.trim_ascii();
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    ensure(
        !digits.is_empty() && digits.chars().all(|c| c.is_digit(radix)),
        "number",
    )?;
    i64::from_str_radix(s, radix).map_err(|_| Fault("number"))
}
impl Val {
    fn nullish(&self) -> bool {
        matches!(self, Undef | Null)
    }
    fn truth(&self) -> bool {
        match self {
            Undef | Null | Bool(false) | Num(0) => false,
            Str(s) => !s.is_empty(),
            _ => true,
        }
    }
    fn kind(&self) -> &'static str {
        match self {
            Undef => "undefined",
            Null | Object(_) | Builtin("Math" | "JSON") => "object",
            Bool(_) => "boolean",
            Num(_) => "number",
            Str(_) => "string",
            _ => "function",
        }
    }
    fn num(&self) -> Run<i64> {
        match self {
            Null => Ok(0),
            Bool(b) => Ok(i64::from(*b)),
            Num(n) => Ok(*n),
            Str(s) if s.trim_ascii().is_empty() => Ok(0),
            Str(s) => parse_number(s, 10),
            _ => Err(Fault("type")),
        }
    }
    fn id(&self) -> Run<usize> {
        if let Object(i) = self {
            Ok(*i)
        } else {
            Err(Fault("type"))
        }
    }
    fn callback(&self) -> Run<usize> {
        if let Val::Function(i) = self {
            Ok(*i)
        } else {
            Err(Fault("type"))
        }
    }
    fn loose(&self, rhs: &Self) -> Run<bool> {
        if self.nullish() && rhs.nullish() {
            return Ok(true);
        }
        if self.kind() != rhs.kind()
            && matches!(self, Str(_) | Num(_) | Bool(_))
            && matches!(rhs, Str(_) | Num(_) | Bool(_))
        {
            return Ok(self.num()? == rhs.num()?);
        }
        Ok(self == rhs)
    }
}
enum Heap {
    Array(Vec<Val>),
    Object {
        pairs: Vec<(S, Val)>,
        proto: Option<usize>,
    },
    Collection {
        set: bool,
        pairs: Vec<(Val, Val)>,
    },
    Pattern(Pattern),
}
struct Binding {
    value: Val,
    constant: bool,
}
struct Vm<'a> {
    code: &'a [Function],
    functions: Vec<(usize, usize)>,
    heap: Vec<Heap>,
    scopes: Frames<Binding>,
    this_name: S,
    output: String,
    depth: usize,
}
impl<'a> Vm<'a> {
    fn new(program: &'a Program, round: i64, seed: i64) -> Self {
        let mut root = Frames::new();
        for name in [
            "print", "Number", "Boolean", "String", "parseInt", "Math", "JSON", "Object", "Array",
            "Map", "Set", "RegExp",
        ] {
            root.insert(
                0,
                name.into(),
                Binding {
                    value: Builtin(name),
                    constant: true,
                },
            );
        }
        for (name, value) in [("this", Undef), ("seed", Num(seed)), ("round", Num(round))] {
            root.insert(
                0,
                name.into(),
                Binding {
                    value,
                    constant: true,
                },
            );
        }
        Self {
            code: &program.functions,
            functions: Vec::new(),
            heap: Vec::new(),
            scopes: root,
            this_name: "this".into(),
            output: String::new(),
            depth: 0,
        }
    }
    fn child(&mut self, parent: usize) -> usize {
        self.scopes.child(parent)
    }
    fn define(&mut self, env: usize, name: S, value: Val, constant: bool) -> Run<()> {
        ensure(
            self.scopes.insert(env, name, Binding { value, constant }),
            "duplicate",
        )
    }
    fn resolve(&self, env: usize, key: &str) -> Run<Slot> {
        self.scopes
            .resolve(env, key)
            .map(|pair| pair.0)
            .ok_or(Fault("name"))
    }
    fn read(&self, env: usize, key: &str) -> Run {
        self.scopes
            .resolve(env, key)
            .map(|pair| pair.1.value.clone())
            .ok_or(Fault("name"))
    }
    fn alloc(&mut self, obj: Heap) -> Val {
        let id = self.heap.len();
        self.heap.push(obj);
        Object(id)
    }
    fn array(&mut self, values: Vec<Val>) -> Val {
        self.alloc(Heap::Array(values))
    }
    fn object(&mut self, proto: Option<usize>) -> Val {
        self.alloc(Heap::Object {
            pairs: vec![],
            proto,
        })
    }
    fn text(&self, v: &Val) -> String {
        match v {
            Undef => "undefined".into(),
            Null => "null".into(),
            Bool(b) => b.to_string(),
            Num(n) => n.to_string(),
            Str(s) => s.to_string(),
            Object(i) => match &self.heap[*i] {
                Heap::Array(items) => self.join(items, ","),
                Heap::Collection { set: true, .. } => "[object Set]".into(),
                Heap::Collection { set: false, .. } => "[object Map]".into(),
                Heap::Pattern(p) => format!("/{}/{}", p.source, p.flags),
                Heap::Object { .. } => "[object Object]".into(),
            },
            _ => "[function]".into(),
        }
    }
    fn key(&self, v: Val) -> S {
        if let Str(s) = v {
            s
        } else {
            self.text(&v).into()
        }
    }
    fn join(&self, items: &[Val], sep: &str) -> String {
        let mut s = String::new();
        for (i, v) in items.iter().enumerate() {
            if i > 0 {
                s.push_str(sep)
            }
            if !v.nullish() {
                s.push_str(&self.text(v))
            }
        }
        s
    }
    fn execute(mut self, program: &Program) -> String {
        if let Err(signal) = self.block(&program.body, 0) {
            let line = match signal {
                Fault(reason) => format!("error {reason}"),
                Signal::Throw(value) => format!("throw {}", self.text(&value)),
                _ => "error control".into(),
            };
            self.output.push_str(&line);
            self.output.push('\n');
        }
        self.output
    }
}

fn script(path: &str) -> io::Result<()> {
    let source = fs::read_to_string(path)?;
    match syntax::parse(&source) {
        Ok(program) => print!("{}", Vm::new(&program, 1, 73).execute(&program)),
        Err(()) => println!("error syntax"),
    }
    Ok(())
}

fn benchmark(rounds: i64) -> io::Result<()> {
    let program = syntax::parse(include_str!("../dispatch.js"))
        .map_err(|_| io::Error::other("dispatch syntax"))?;
    let mut totals = [0; 4];
    let mut state = 73i64;
    let mut hash = 17i64;
    for round in 1..=rounds {
        state = state * 48271 % 2147483647;
        let line = Vm::new(&program, round, state).execute(&program);
        let mut fields = line.split_whitespace();
        for i in 0..5 {
            let x = fields
                .next()
                .and_then(|s| s.parse::<i64>().ok())
                .ok_or_else(|| io::Error::other(format!("bad dispatch reply: {line}")))?;
            if i < 4 {
                totals[i] += x
            }
            hash = (hash * 65599 + x).rem_euclid(1000000007);
        }
        if fields.next().is_some() {
            return Err(io::Error::other("extra dispatch output"));
        }
    }
    let [fees, tips, minutes, rush] = totals;
    println!("script_interpreter rounds={rounds} fees={fees} tips={tips} minutes={minutes} rush={rush} checksum={hash}");
    Ok(())
}
pub fn run() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [mode, path] if mode == "script" => script(path),
        [n] => benchmark(
            n.parse()
                .ok()
                .filter(|n| (1..=100000).contains(n))
                .ok_or_else(|| io::Error::other("rounds"))?,
        ),
        _ => Err(io::Error::other(
            "usage: script_interpreter N | script PATH",
        )),
    }
}
