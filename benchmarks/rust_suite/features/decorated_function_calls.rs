//! Calls a function through a decorator that wraps it.
type Rule = Box<dyn Fn(i64) -> i64>;

fn limited(rule: Rule) -> Rule {
    Box::new(move |value| rule(value).min(500))
}

fn shifted(rule: Rule) -> Rule {
    Box::new(move |value| rule(value + 3))
}

fn rule(value: i64) -> i64 {
    value * value % 1009
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let rule = limited(shifted(Box::new(rule)));
    let mut total = 0;
    for i in 0..n {
        total += rule(i);
    }
    println!("decorated_function_calls n={n} total={total}");
}
