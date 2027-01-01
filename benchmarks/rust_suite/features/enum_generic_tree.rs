//! Folds a generic list made of enum cells that own the next cell.
enum Chain<T> {
    End,
    Link(T, Box<Chain<T>>),
}

fn total(chain: &Chain<i64>) -> i64 {
    match chain {
        Chain::End => 0,
        Chain::Link(value, rest) => value + total(rest),
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut sum = 0;
    for i in 0..n {
        let mut chain = Chain::End;
        for k in 0..8 {
            chain = Chain::Link(i % 10 + k, Box::new(chain));
        }
        sum += total(&chain);
    }
    println!("enum_generic_tree n={n} total={sum}");
}
