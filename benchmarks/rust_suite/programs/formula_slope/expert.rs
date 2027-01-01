//! Works out the slope of random formulas in one flat list of nodes that is reused for
//! every formula. Slopes are simplified as they are made, share the parts they have in
//! common, and carry their sizes and values with them.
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
enum Kind {
    Number(i64),
    Variable,
    Sum(u32, u32),
    Product(u32, u32),
    Sine(u32),
}

/// The value of a formula and its size once simplified. `number` is set when it has no
/// variable in it.
#[derive(Clone, Copy)]
struct Simple {
    number: Option<i64>,
    value: f64,
    size: usize,
}

fn number(value: i64) -> Simple {
    Simple {
        number: Some(value),
        value: value as f64,
        size: 1,
    }
}

fn sum(a: Simple, b: Simple) -> Simple {
    match (a.number, b.number) {
        (Some(a), Some(b)) => number(a + b),
        (Some(0), _) => b,
        (_, Some(0)) => a,
        _ => Simple {
            number: None,
            value: a.value + b.value,
            size: 1 + a.size + b.size,
        },
    }
}

fn product(a: Simple, b: Simple) -> Simple {
    match (a.number, b.number) {
        (Some(0), _) | (_, Some(0)) => number(0),
        (Some(a), Some(b)) => number(a * b),
        (Some(1), _) => b,
        (_, Some(1)) => a,
        _ => Simple {
            number: None,
            value: a.value * b.value,
            size: 1 + a.size + b.size,
        },
    }
}

/// What one node of the formula gives: its raw size, the raw size of its slope, and both
/// once simplified.
#[derive(Clone, Copy)]
struct Result {
    size: usize,
    slope_size: usize,
    simple: Simple,
    slope: Simple,
}

/// Children come before their parents, so one pass over the list is enough.
fn make_formula(depth: usize, rng: &mut Rng, nodes: &mut Vec<Kind>) -> u32 {
    let kind = rng.next() % 6;
    let node = if depth == 0 || kind == 0 {
        if rng.next() % 3 == 0 {
            Kind::Number(rng.next() % 5)
        } else {
            Kind::Variable
        }
    } else {
        let first = make_formula(depth - 1, rng, nodes);
        match kind {
            1 | 2 => Kind::Sum(first, make_formula(depth - 1, rng, nodes)),
            3 | 4 => Kind::Product(first, make_formula(depth - 1, rng, nodes)),
            _ => Kind::Sine(first),
        }
    };
    nodes.push(node);
    nodes.len() as u32 - 1
}

fn work_out(node: Kind, x: f64, done: &[Result]) -> Result {
    let of = |at: u32| done[at as usize];
    match node {
        Kind::Number(value) => Result {
            size: 1,
            slope_size: 1,
            simple: number(value),
            slope: number(0),
        },
        Kind::Variable => Result {
            size: 1,
            slope_size: 1,
            simple: Simple {
                number: None,
                value: x,
                size: 1,
            },
            slope: number(1),
        },
        Kind::Sum(a, b) => Result {
            size: 1 + of(a).size + of(b).size,
            slope_size: 1 + of(a).slope_size + of(b).slope_size,
            simple: sum(of(a).simple, of(b).simple),
            slope: sum(of(a).slope, of(b).slope),
        },
        Kind::Product(a, b) => {
            let (a, b) = (of(a), of(b));
            Result {
                size: 1 + a.size + b.size,
                slope_size: 3 + a.slope_size + b.size + a.size + b.slope_size,
                simple: product(a.simple, b.simple),
                slope: sum(product(a.slope, b.simple), product(a.simple, b.slope)),
            }
        }
        Kind::Sine(a) => {
            let a = of(a);
            let (sine, cosine) = a.simple.value.sin_cos();
            let wrap = |value| Simple {
                number: None,
                value,
                size: 1 + a.simple.size,
            };
            Result {
                size: 1 + a.size,
                slope_size: 2 + a.size + a.slope_size,
                simple: wrap(sine),
                slope: product(wrap(cosine), a.slope),
            }
        }
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 241 };
    let mut before = 0;
    let mut after = 0;
    let mut total = 0.0;
    let mut nodes = Vec::new();
    let mut done = Vec::new();
    for _ in 0..count {
        nodes.clear();
        done.clear();
        make_formula(9, &mut rng, &mut nodes);
        let x = 0.5 + (rng.next() % 100) as f64 / 200.0;
        for &node in &nodes {
            done.push(work_out(node, x, &done));
        }
        let whole = done[done.len() - 1];
        before += whole.slope_size;
        after += whole.slope.size;
        total += whole.slope.value.atan();
    }
    println!("formula_slope count={count} before={before} after={after} total={total:.6}");
}
