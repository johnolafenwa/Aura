//! Shuffles a list with swap, then follows it as a permutation.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut order: Vec<i64> = (0..n).collect();
    let mut seed = 17;
    for i in (1..n).rev() {
        seed = step(seed);
        order.swap(i as usize, (seed % (i + 1)) as usize);
    }
    order.reverse();
    let mut at = 0;
    let mut check = 0;
    for i in 0..n {
        at = order[at as usize] ^ (i % 2);
        if at >= n {
            at = 0;
        }
        check = (check * 7 + at) % 1000000007;
    }
    println!("list_swap_shuffle n={n} first={} check={check}", order[0]);
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
