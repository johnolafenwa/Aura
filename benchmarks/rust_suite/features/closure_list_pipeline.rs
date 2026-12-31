//! Sends each number through a list of functions.
fn halve(value: i64) -> i64 {
    value / 2
}

fn spread(value: i64) -> i64 {
    value * 7 % 10007
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let offset = n % 17;
    let steps: Vec<Box<dyn Fn(i64) -> i64>> = vec![
        Box::new(halve),
        Box::new(spread),
        Box::new(move |value| value + offset),
        Box::new(|value| value ^ 85),
        Box::new(spread),
    ];
    let mut total = 0;
    for i in 0..n {
        let mut value = i;
        for change in &steps {
            value = change(value);
        }
        total += value;
    }
    println!("closure_list_pipeline n={n} total={total}");
}
