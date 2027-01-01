fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut total = 0;
    let mut x = 71i64;

    for _i in 0..n {
        x = x * 48271 % 2147483647;
        total += (2000.0 * ((1 + x % 32767) as f64 / 32768.0).log10()).round() as i64;
    }
    println!("sound_meter records={n} centibels={total}");
}
