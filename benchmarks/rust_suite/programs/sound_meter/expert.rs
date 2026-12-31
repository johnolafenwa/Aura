fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut total = 0;
    let mut x = 71i64;

    let levels: Vec<i64> = (1..=32767)
        .map(|v| (2000.0 * (v as f64 / 32768.0).log10()).round() as i64)
        .collect();
    for _i in 0..n {
        x = x * 48271 % 2147483647;
        total += levels[(x % 32767) as usize];
    }
    println!("sound_meter records={n} centibels={total}");
}
