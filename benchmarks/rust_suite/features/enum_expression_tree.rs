//! Builds a tree of sums and products and works it out.
enum Expr {
    Number(i64),
    Add(Box<Expr>, Box<Expr>),
    Multiply(Box<Expr>, Box<Expr>),
}

fn build(low: i64, high: i64) -> Expr {
    if high - low <= 1 {
        return Expr::Number(low % 7 + 1);
    }
    let middle = (low + high) / 2;
    if (high - low) % 5 == 0 {
        return Expr::Multiply(Box::new(build(low, middle)), Box::new(build(middle, high)));
    }
    Expr::Add(Box::new(build(low, middle)), Box::new(build(middle, high)))
}

fn evaluate(expr: &Expr) -> i64 {
    match expr {
        Expr::Number(value) => *value,
        Expr::Add(left, right) => (evaluate(left) + evaluate(right)) % 1000003,
        Expr::Multiply(left, right) => evaluate(left) * evaluate(right) % 1000003,
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let tree = build(0, n);
    let mut total = 0;
    for _ in 0..5 {
        total += evaluate(&tree);
    }
    println!("enum_expression_tree n={n} total={total}");
}
