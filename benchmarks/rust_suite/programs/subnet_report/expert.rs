fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut total = 0;
    let mut x = 71i64;

    for i in 0..n {
        x = x * 48271 % 2147483647;
        // Classify before serializing the generated IPv4 address.
        if x % 256 < 64 {
            total += (x / 256 % 256) * 256 + 1 + i % 254;
        }
    }
    println!("subnet_report records={n} hosts={total}");
}
