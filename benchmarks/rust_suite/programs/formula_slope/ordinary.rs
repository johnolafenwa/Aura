//! Works out the slope of random formulas by rewriting them, as a computer algebra system
//! does: differentiate, simplify, and check the result with numbers.
use Formula::*;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(Clone)]
enum Formula {
    Number(i64),
    Variable,
    Sum(Box<Formula>, Box<Formula>),
    Product(Box<Formula>, Box<Formula>),
    Sine(Box<Formula>),
    Cosine(Box<Formula>),
}

fn sum(left: Formula, right: Formula) -> Formula {
    Sum(Box::new(left), Box::new(right))
}

fn product(left: Formula, right: Formula) -> Formula {
    Product(Box::new(left), Box::new(right))
}

fn make_formula(depth: usize, rng: &mut Rng) -> Formula {
    let kind = rng.next() % 6;
    if depth == 0 || kind == 0 {
        if rng.next() % 3 == 0 {
            return Number(rng.next() % 5);
        }
        return Variable;
    }
    if kind < 3 {
        let left = make_formula(depth - 1, rng);
        return sum(left, make_formula(depth - 1, rng));
    }
    if kind < 5 {
        let left = make_formula(depth - 1, rng);
        return product(left, make_formula(depth - 1, rng));
    }
    Sine(Box::new(make_formula(depth - 1, rng)))
}

fn slope(formula: &Formula) -> Formula {
    match formula {
        Number(_) => Number(0),
        Variable => Number(1),
        Sum(left, right) => sum(slope(left), slope(right)),
        Product(left, right) => sum(
            Product(Box::new(slope(left)), right.clone()),
            Product(left.clone(), Box::new(slope(right))),
        ),
        Sine(inner) => product(Cosine(inner.clone()), slope(inner)),
        Cosine(inner) => product(product(Number(-1), Sine(inner.clone())), slope(inner)),
    }
}

/// Drops zeros and ones, and works out what has no variable in it.
fn simplify(formula: Formula) -> Formula {
    match formula {
        Sum(left, right) => match (simplify(*left), simplify(*right)) {
            (Number(a), Number(b)) => Number(a + b),
            (Number(0), other) | (other, Number(0)) => other,
            (left, right) => sum(left, right),
        },
        Product(left, right) => match (simplify(*left), simplify(*right)) {
            (Number(0), _) | (_, Number(0)) => Number(0),
            (Number(a), Number(b)) => Number(a * b),
            (Number(1), other) | (other, Number(1)) => other,
            (left, right) => product(left, right),
        },
        Sine(inner) => Sine(Box::new(simplify(*inner))),
        Cosine(inner) => Cosine(Box::new(simplify(*inner))),
        other => other,
    }
}

fn value_at(formula: &Formula, x: f64) -> f64 {
    match formula {
        Number(value) => *value as f64,
        Variable => x,
        Sum(left, right) => value_at(left, x) + value_at(right, x),
        Product(left, right) => value_at(left, x) * value_at(right, x),
        Sine(inner) => value_at(inner, x).sin(),
        Cosine(inner) => value_at(inner, x).cos(),
    }
}

fn size_of(formula: &Formula) -> usize {
    match formula {
        Sum(left, right) | Product(left, right) => 1 + size_of(left) + size_of(right),
        Sine(inner) | Cosine(inner) => 1 + size_of(inner),
        _ => 1,
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 241 };
    let mut before = 0;
    let mut after = 0;
    let mut total = 0.0;
    for _ in 0..count {
        let formula = make_formula(9, &mut rng);
        let raw = slope(&formula);
        before += size_of(&raw);
        let simple = simplify(raw);
        after += size_of(&simple);
        let x = 0.5 + (rng.next() % 100) as f64 / 200.0;
        // Large slopes would drown the small ones.
        total += value_at(&simple, x).atan();
    }
    println!("formula_slope count={count} before={before} after={after} total={total:.6}");
}
