//! Sorts numbers and enum values with guards and or-patterns.
enum Token {
    Digit(i64),
    Sign(i64),
    Space,
    Line,
}

fn weigh(token: &Token) -> i64 {
    match token {
        Token::Digit(value) if *value > 6 => value * 2,
        Token::Digit(value) => *value,
        Token::Sign(43 | 45) => 3,
        Token::Sign(_) => 1,
        Token::Space | Token::Line => 0,
    }
}

fn name(value: i64) -> i64 {
    match value {
        0 => 10,
        1..=3 => 20,
        other if other % 2 == 0 => 30,
        _ => 40,
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 19;
    let mut weight = 0;
    let mut names = 0;
    for _ in 0..n {
        seed = step(seed);
        let token = match seed / 16 % 4 {
            0 => Token::Digit(seed % 10),
            1 => Token::Sign(40 + seed % 8),
            2 => Token::Line,
            _ => Token::Space,
        };
        weight += weigh(&token);
        names += name(seed % 8);
    }
    println!("enum_guards_ranges n={n} weight={weight} names={names}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
