//! Loops over an object that makes the next number itself.
struct Fibonacci {
    a: i64,
    b: i64,
    left: i64,
}

impl Iterator for Fibonacci {
    type Item = i64;

    fn next(&mut self) -> Option<i64> {
        if self.left == 0 {
            return None;
        }
        self.left -= 1;
        let value = self.a;
        self.a = self.b;
        self.b = (value + self.b) % 1000000007;
        Some(value)
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut total = 0;
    for value in (Fibonacci {
        a: 0,
        b: 1,
        left: n,
    }) {
        total += value % 10;
    }
    println!("iterator_class_loop n={n} total={total}");
}
