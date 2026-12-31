//! Turns objects into text through their own display method.
use std::fmt;

struct Money {
    cents: i64,
}

struct Line {
    name: String,
    price: Money,
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "${}.{:02}", self.cents / 100, self.cents % 100)
    }
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}: {}", self.name, self.price)
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut total = 0;
    let mut last = String::new();
    for i in 0..n {
        let line = Line {
            name: format!("item{}", i % 100),
            price: Money {
                cents: i * 13 % 100000,
            },
        };
        last = format!("[{line}]");
        total += last.len();
    }
    println!("text_print_objects n={n} total={total} last={last}");
}
