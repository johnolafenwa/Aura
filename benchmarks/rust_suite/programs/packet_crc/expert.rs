fn main() {
    let n: i64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut total = 0;
    let mut x = 71i64;
    #[link(name = "z")]
    extern "C" {
        fn crc32_z(seed: u64, data: *const u8, n: usize) -> u64;
    }
    use std::fmt::Write;
    let mut packet = String::with_capacity(32);
    for i in 0..n {
        x = x * 48271 % 2147483647;
        packet.clear();
        writeln!(packet, "{i}:{x}").unwrap();
        // The slice lives through the call and its length is in bytes.
        total = unsafe { crc32_z(total, packet.as_ptr(), packet.len()) };
    }
    println!("packet_crc records={n} crc={total}");
}
