//! Calls small functions that call themselves.
fn paths(row: i64, column: i64) -> i64 {
    if row == 0 || column == 0 {
        return 1;
    }
    paths(row - 1, column) + paths(row, column - 1)
}

fn is_even(value: i64) -> bool {
    if value == 0 {
        return true;
    }
    is_odd(value - 1)
}

fn is_odd(value: i64) -> bool {
    if value == 0 {
        return false;
    }
    is_even(value - 1)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut total = 0;
    let mut even = 0;
    for i in 0..n {
        total += paths(4 + i % 3, 5);
        if is_even(i % 200) {
            even += 1;
        }
    }
    println!("integer_recursion n={n} total={total} even={even}");
}
