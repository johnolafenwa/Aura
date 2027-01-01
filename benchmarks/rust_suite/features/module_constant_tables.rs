//! Reads lookup tables defined once at the top of the file.
const SCORES: [i64; 16] = [3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3];
const NAMES: [&str; 4] = ["add", "load", "store", "jump"];
const LIMIT: i64 = 1000000007;

fn score(at: i64) -> i64 {
    SCORES[(at % 16) as usize]
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut check = 7;
    let mut letters = 0;
    for i in 0..n {
        check = (check * 31 + score(i + check % 5)) % LIMIT;
        letters += NAMES[(check % 4) as usize].len();
    }
    println!("module_constant_tables n={n} check={check} letters={letters}");
}
