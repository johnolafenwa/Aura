fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut total = 0;
    let mut x = 71i64;

    for i in 0..n {
        x = x * 48271 % 2147483647;
        let text = format!("10.{}.{}.{}", x % 256, x / 256 % 256, 1 + i % 254);
        let address = u32::from(text.parse::<std::net::Ipv4Addr>().unwrap());
        if address >> 16 & 255 < 64 {
            total += (address & 65535) as i64;
        }
    }
    println!("subnet_report records={n} hosts={total}");
}
