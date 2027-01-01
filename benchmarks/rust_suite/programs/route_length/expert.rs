fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut total = 0;
    let mut x = 71i64;
    let (mut a, mut b) = (0, 0);

    for _i in 0..n {
        x = x * 48271 % 2147483647;
        let (c, d) = (x % 10000, x / 10000 % 10000);
        let (dx, dy) = (c - a, d - b);
        total += (((dx * dx + dy * dy) as f64).sqrt() * 100.0 + 0.5) as i64;
        (a, b) = (c, d);
    }
    println!("route_length records={n} centimeters={total}");
}
