//! Hashes a buffer with the blake3 crate, using every CPU for the long input.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn first_word(digest: &blake3::Hash) -> u32 {
    u32::from_le_bytes(digest.as_bytes()[..4].try_into().unwrap())
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 19 };
    let block: Vec<u8> = (0..100000).map(|_| (rng.next() % 256) as u8).collect();
    let data = block.repeat(size);
    let long = blake3::Hasher::new().update_rayon(&data).finalize();
    let mut folded = 0;
    for turn in 0..size * 6000 {
        let start = turn % 90000;
        folded ^= first_word(&blake3::hash(&data[start..start + turn % 200]));
    }
    println!(
        "blake3_hash bytes={} digest={} short={folded}",
        data.len(),
        long.to_hex()
    );
}
