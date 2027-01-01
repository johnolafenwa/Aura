fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut total = 0;
    let mut x = 71i64;

    for i in 0..n {
        x = x * 48271 % 2147483647;
        // For generated names the glob tests the leading node digit and extension.
        let node = x % 87;
        if x % 3 != 0 && ((1..=5).contains(&node) || (10..60).contains(&node)) {
            total += i + 1;
        }
    }
    println!("backup_filter records={n} selected={total}");
}
