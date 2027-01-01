//! Combines sets with the union, intersection and difference operators.
use std::collections::HashSet;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let twos: HashSet<i64> = (0..n).map(|i| i * 2).collect();
    let threes: HashSet<i64> = (0..n).map(|i| i * 3).collect();
    let both = &twos & &threes;
    let either = &twos | &threes;
    let only = &twos - &threes;
    let one = &twos ^ &threes;
    let show = |set: &HashSet<i64>| format!("{}/{}", set.len(), set.iter().sum::<i64>());
    println!(
        "set_algebra n={n} both={} either={} only={} one={}",
        show(&both),
        show(&either),
        show(&only),
        show(&one)
    );
}
