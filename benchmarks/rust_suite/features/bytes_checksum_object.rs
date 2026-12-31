//! Updates a CRC-32 kept in an object, one byte at a time.
struct Checksum {
    table: Vec<u32>,
    state: u32,
}

impl Checksum {
    fn update(&mut self, data: &[u8]) {
        for &value in data {
            let at = (self.state ^ value as u32) & 255;
            self.state = self.table[at as usize] ^ (self.state >> 8);
        }
    }
}

fn make_table() -> Vec<u32> {
    (0..256u32)
        .map(|i| {
            (0..8).fold(i, |value, _| {
                if value & 1 == 1 {
                    (value >> 1) ^ 0xEDB88320
                } else {
                    value >> 1
                }
            })
        })
        .collect()
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let data = "123456789".repeat(n as usize / 9 + 1).into_bytes();
    let mut sum = Checksum {
        table: make_table(),
        state: 0xFFFFFFFF,
    };
    sum.update(b"123456789");
    let known = sum.state ^ 0xFFFFFFFF;
    for _ in 0..4 {
        sum.update(&data);
    }
    println!(
        "bytes_checksum_object n={n} known={known:x} crc={:x}",
        sum.state
    );
}
