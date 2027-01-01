//! Uses a list as a stack of ranges still to be split.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut stack = vec![n];
    let mut pieces = 0;
    let mut total = 0;
    let mut deepest = 0;
    while let Some(size) = stack.pop() {
        if size <= 2 {
            pieces += 1;
            total += size * (pieces % 5);
        } else {
            let third = size / 3;
            stack.push(third);
            stack.push(size - third);
        }
        deepest = deepest.max(stack.len());
    }
    println!("list_pop_stack n={n} pieces={pieces} total={total} deepest={deepest}");
}
