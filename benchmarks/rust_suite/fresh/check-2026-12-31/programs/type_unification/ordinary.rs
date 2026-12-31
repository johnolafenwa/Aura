// Infer types for a small functional language by unification. See ../../SPEC.md.
use std::collections::HashMap;

const MOD: i64 = 1000000007;
const DEPTH: i64 = 5;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

enum Expr {
    Number(#[allow(dead_code)] i64),
    Boolean(#[allow(dead_code)] bool),
    Variable(String),
    Function(String, Box<Expr>),
    Call(Box<Expr>, Box<Expr>),
    Let(String, Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Pair(Box<Expr>, Box<Expr>),
}

#[derive(Clone)]
enum Type {
    Variable(i64),
    Number,
    Boolean,
    Function(Box<Type>, Box<Type>),
    Pair(Box<Type>, Box<Type>),
}

enum TypeError {
    Mismatch,
    Infinite,
    Unbound(String),
}

#[derive(Clone)]
struct Scheme {
    variables: Vec<i64>,
    body: Type,
}

struct Named {
    name: String,
    scheme: Scheme,
}

struct Checker {
    bindings: HashMap<i64, Type>,
    environment: Vec<Named>,
    next_variable: i64,
    unifications: i64,
}

impl Checker {
    fn fresh(&mut self) -> Type {
        self.next_variable += 1;
        Type::Variable(self.next_variable)
    }

    fn resolve(&self, item: &Type) -> Type {
        // The type with every bound variable replaced.
        match item {
            Type::Variable(number) => match self.bindings.get(number) {
                Some(bound) => self.resolve(bound),
                None => Type::Variable(*number),
            },
            Type::Number => Type::Number,
            Type::Boolean => Type::Boolean,
            Type::Function(argument, result) => Type::Function(Box::new(self.resolve(argument)), Box::new(self.resolve(result))),
            Type::Pair(first, second) => Type::Pair(Box::new(self.resolve(first)), Box::new(self.resolve(second))),
        }
    }

    fn unify(&mut self, left: &Type, right: &Type) -> Result<(), TypeError> {
        self.unifications += 1;
        let (left, right) = (self.resolve(left), self.resolve(right));
        match (&left, &right) {
            (Type::Variable(first), Type::Variable(second)) if first == second => Ok(()),
            (Type::Variable(number), other) | (other, Type::Variable(number)) => {
                if occurs(*number, other) {
                    return Err(TypeError::Infinite);
                }
                self.bindings.insert(*number, other.clone());
                Ok(())
            }
            (Type::Number, Type::Number) | (Type::Boolean, Type::Boolean) => Ok(()),
            (Type::Function(a, b), Type::Function(c, d)) | (Type::Pair(a, b), Type::Pair(c, d)) => {
                self.unify(a, c)?;
                self.unify(b, d)
            }
            _ => Err(TypeError::Mismatch),
        }
    }

    fn instantiate(&mut self, scheme: &Scheme) -> Type {
        let mut renamed = HashMap::new();
        for variable in &scheme.variables {
            renamed.insert(*variable, self.fresh());
        }
        substitute(&scheme.body, &renamed)
    }

    fn generalise(&self, item: &Type) -> Scheme {
        let body = self.resolve(item);
        let mut inside = Vec::new();
        free_variables(&body, &mut inside);
        let mut outside = Vec::new();
        for named in &self.environment {
            let mut found = Vec::new();
            free_variables(&self.resolve(&named.scheme.body), &mut found);
            for variable in found {
                if !named.scheme.variables.contains(&variable) {
                    outside.push(variable);
                }
            }
        }
        inside.retain(|variable| !outside.contains(variable));
        Scheme { variables: inside, body }
    }

    fn infer(&mut self, expr: &Expr) -> Result<Type, TypeError> {
        match expr {
            Expr::Number(_) => Ok(Type::Number),
            Expr::Boolean(_) => Ok(Type::Boolean),
            Expr::Variable(name) => {
                for position in (0..self.environment.len()).rev() {
                    if self.environment[position].name == *name {
                        let scheme = self.environment[position].scheme.clone();
                        return Ok(self.instantiate(&scheme));
                    }
                }
                Err(TypeError::Unbound(name.clone()))
            }
            Expr::Function(name, body) => {
                let argument = self.fresh();
                self.environment.push(Named { name: name.clone(), scheme: Scheme { variables: Vec::new(), body: argument.clone() } });
                let result = self.infer(body)?;
                self.environment.pop();
                Ok(Type::Function(Box::new(argument), Box::new(result)))
            }
            Expr::Call(function, argument) => {
                let called = self.infer(function)?;
                let given = self.infer(argument)?;
                let result = self.fresh();
                self.unify(&called, &Type::Function(Box::new(given), Box::new(result.clone())))?;
                Ok(result)
            }
            Expr::Let(name, value, body) => {
                let bound = self.infer(value)?;
                let scheme = self.generalise(&bound);
                self.environment.push(Named { name: name.clone(), scheme });
                let result = self.infer(body)?;
                self.environment.pop();
                Ok(result)
            }
            Expr::If(condition, yes, no) => {
                let tested = self.infer(condition)?;
                self.unify(&tested, &Type::Boolean)?;
                let first = self.infer(yes)?;
                let second = self.infer(no)?;
                self.unify(&first, &second)?;
                Ok(first)
            }
            Expr::Pair(first, second) => {
                let left = self.infer(first)?;
                let right = self.infer(second)?;
                Ok(Type::Pair(Box::new(left), Box::new(right)))
            }
        }
    }
}

fn occurs(number: i64, item: &Type) -> bool {
    match item {
        Type::Variable(other) => number == *other,
        Type::Number | Type::Boolean => false,
        Type::Function(first, second) | Type::Pair(first, second) => occurs(number, first) || occurs(number, second),
    }
}

fn substitute(item: &Type, renamed: &HashMap<i64, Type>) -> Type {
    match item {
        Type::Variable(number) => match renamed.get(number) {
            Some(replacement) => replacement.clone(),
            None => Type::Variable(*number),
        },
        Type::Number => Type::Number,
        Type::Boolean => Type::Boolean,
        Type::Function(argument, result) => {
            Type::Function(Box::new(substitute(argument, renamed)), Box::new(substitute(result, renamed)))
        }
        Type::Pair(first, second) => Type::Pair(Box::new(substitute(first, renamed)), Box::new(substitute(second, renamed))),
    }
}

fn free_variables(item: &Type, found: &mut Vec<i64>) {
    match item {
        Type::Variable(number) => {
            if !found.contains(number) {
                found.push(*number);
            }
        }
        Type::Number | Type::Boolean => {}
        Type::Function(first, second) | Type::Pair(first, second) => {
            free_variables(first, found);
            free_variables(second, found);
        }
    }
}

fn show(item: &Type, names: &mut Vec<i64>) -> String {
    match item {
        Type::Variable(number) => {
            if !names.contains(number) {
                names.push(*number);
            }
            format!("t{}", names.iter().position(|name| name == number).unwrap())
        }
        Type::Number => "num".to_string(),
        Type::Boolean => "bool".to_string(),
        Type::Function(argument, result) => {
            let left = show(argument, names);
            let right = show(result, names);
            format!("({left} -> {right})")
        }
        Type::Pair(first, second) => {
            let left = show(first, names);
            let right = show(second, names);
            format!("({left}, {right})")
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Number,
    Boolean,
    Pair,
    Function,
}

struct Known {
    name: String,
    kind: Kind,
}

struct Writer {
    rng: Rng,
    scope: Vec<Known>,
    next_name: i64,
}

impl Writer {
    fn pick_kind(&mut self) -> Kind {
        match self.rng.next() % 4 {
            0 => Kind::Number,
            1 => Kind::Boolean,
            2 => Kind::Pair,
            _ => Kind::Function,
        }
    }

    fn new_name(&mut self) -> String {
        self.next_name += 1;
        format!("v{}", self.next_name)
    }

    fn leaf(&mut self, kind: Kind) -> Expr {
        if self.rng.next() % 3 > 0 {
            for known in self.scope.iter().rev() {
                if known.kind == kind {
                    return Expr::Variable(known.name.clone());
                }
            }
        }
        match kind {
            Kind::Number => Expr::Number(self.rng.next() % 100),
            Kind::Boolean => Expr::Boolean(self.rng.next() % 2 == 0),
            Kind::Pair => Expr::Pair(Box::new(Expr::Number(1)), Box::new(Expr::Number(2))),
            Kind::Function => {
                let name = self.new_name();
                Expr::Function(name.clone(), Box::new(Expr::Variable(name)))
            }
        }
    }

    fn bind(&mut self, name: &str, bound: Kind, kind: Kind, depth: i64) -> Box<Expr> {
        self.scope.push(Known { name: name.to_string(), kind: bound });
        let body = self.write(kind, depth);
        self.scope.pop();
        body
    }

    fn write(&mut self, wanted: Kind, depth: i64) -> Box<Expr> {
        let mut kind = wanted;
        if self.rng.next() % 200 == 0 {
            kind = self.pick_kind();
        }
        if depth == 0 {
            return Box::new(self.leaf(kind));
        }
        if self.rng.next() % 300 == 0 {
            let name = self.new_name();
            let call = Expr::Call(Box::new(Expr::Variable(name.clone())), Box::new(Expr::Variable(name.clone())));
            return Box::new(Expr::Function(name, Box::new(call)));
        }
        Box::new(match self.rng.next() % 6 {
            0 => {
                let name = self.new_name();
                let bound = self.pick_kind();
                let value = self.write(bound, depth - 1);
                let body = self.bind(&name, bound, kind, depth - 1);
                Expr::Let(name, value, body)
            }
            1 => {
                let condition = self.write(Kind::Boolean, depth - 1);
                let yes = self.write(kind, depth - 1);
                let no = self.write(kind, depth - 1);
                Expr::If(condition, yes, no)
            }
            2 => {
                let name = self.new_name();
                let bound = self.pick_kind();
                let body = self.bind(&name, bound, kind, depth - 1);
                let argument = self.write(bound, depth - 1);
                Expr::Call(Box::new(Expr::Function(name, body)), argument)
            }
            _ => self.combine(kind, depth),
        })
    }

    fn call_named(&mut self, name: &str, depth: i64) -> Expr {
        let left = self.write(Kind::Number, depth - 1);
        let right = self.write(Kind::Number, depth - 1);
        Expr::Call(Box::new(Expr::Call(Box::new(Expr::Variable(name.to_string())), left)), right)
    }

    fn combine(&mut self, kind: Kind, depth: i64) -> Expr {
        match kind {
            Kind::Number => {
                if self.rng.next() % 3 == 0 {
                    return Expr::Call(Box::new(Expr::Variable("first".to_string())), self.write(Kind::Pair, depth - 1));
                }
                self.call_named("add", depth)
            }
            Kind::Boolean => self.call_named("less", depth),
            Kind::Pair => {
                let left = self.write(Kind::Number, depth - 1);
                let kind = self.pick_kind();
                let right = self.write(kind, depth - 1);
                Expr::Pair(left, right)
            }
            Kind::Function => {
                let name = self.new_name();
                let bound = self.pick_kind();
                let kind = self.pick_kind();
                let body = self.bind(&name, bound, kind, depth - 1);
                Expr::Function(name, body)
            }
        }
    }
}

fn function(argument: Type, result: Type) -> Type {
    Type::Function(Box::new(argument), Box::new(result))
}

fn number_function(result: Type) -> Scheme {
    Scheme { variables: Vec::new(), body: function(Type::Number, function(Type::Number, result)) }
}

fn make_checker() -> Checker {
    let pair = Type::Pair(Box::new(Type::Variable(1)), Box::new(Type::Variable(2)));
    let first = Scheme { variables: vec![1, 2], body: function(pair, Type::Variable(1)) };
    Checker {
        bindings: HashMap::new(),
        environment: vec![
            Named { name: "add".to_string(), scheme: number_function(Type::Number) },
            Named { name: "less".to_string(), scheme: number_function(Type::Boolean) },
            Named { name: "first".to_string(), scheme: first },
        ],
        next_variable: 2,
        unifications: 0,
    }
}

fn main() {
    let programs: i64 = std::env::args().nth(1).and_then(|text| text.parse().ok()).expect("usage: type_unification <programs>");
    let mut writer = Writer { rng: Rng { state: 4409 }, scope: Vec::new(), next_name: 0 };
    let mut typed = 0;
    let mut mismatched = 0;
    let mut infinite = 0;
    let mut unifications = 0;
    let mut text_bytes = 0;
    let mut checksum = 0;
    for _ in 0..programs {
        let kind = writer.pick_kind();
        let program = writer.write(kind, DEPTH);
        let mut checker = make_checker();
        match checker.infer(&program) {
            Ok(found) => {
                typed += 1;
                let text = show(&checker.resolve(&found), &mut Vec::new());
                text_bytes += text.len();
                for byte in text.bytes() {
                    checksum = (checksum * 31 + byte as i64) % MOD;
                }
            }
            Err(TypeError::Mismatch) => mismatched += 1,
            Err(TypeError::Infinite) => infinite += 1,
            Err(TypeError::Unbound(name)) => println!("unbound name {name}"),
        }
        unifications += checker.unifications;
    }
    println!(
        "type_unification programs={programs} typed={typed} mismatched={mismatched} infinite={infinite} unifications={unifications} text_bytes={text_bytes} checksum={checksum}"
    );
}
